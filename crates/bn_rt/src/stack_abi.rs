// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The stack check of compiled programs (0.7.md, "Recursion depth"):
//! before each BN call, whether the caller's frame is close to
//! the end of the running thread's stack, so the program stops with
//! `STACK_OVERFLOW` instead of a crash. The bounds come from the operating
//! system, once per thread (`ASYNC` workers have stacks of their own).

use std::{
    cell::Cell,
    ffi::c_void,
    sync::atomic::{AtomicPtr, AtomicUsize, Ordering},
};

/// Stack left below the frame when the check trips: room for the
/// `STACK_OVERFLOW` report.
const STACK_MARGIN: usize = 256 * 1024;

/// The same on a program thread, which has it beyond `program.stack_bytes`; `bni`
/// needs more than a compiled program for one more call and the report.
const PROGRAM_STACK_MARGIN: usize = 8 * 1024 * 1024;

/// The thread-local storage of the compiled program, its `STATIC` fields: some
/// systems (glibc) take it from the stack asked for a thread.
static THREAD_STORAGE: AtomicUsize = AtomicUsize::new(0);

/// Exit status of a program whose thread did not start.
const PROGRAM_NOT_RUN: i32 = 2;

thread_local! {
    /// The stack BN calls may use on this program thread.
    static PROGRAM_STACK: Cell<Option<usize>> = const { Cell::new(None) };
    /// The lowest frame address a BN call may start from on this thread;
    /// `0` until computed.
    static LIMIT: Cell<usize> = const { Cell::new(0) };
}

/// `1` when a BN call from `frame` to a function whose own frame has `bytes`
/// bytes would exhaust the stack, else `0`. The stack grows down on every native
/// target `bnc` emits for.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_stack_check(frame: *const u8, bytes: usize) -> i32 {
    let limit = LIMIT.with(|limit| {
        if limit.get() == 0 {
            // `1` when the bounds are unknown: no frame is below it. This
            // runs at every recursive call, so only the step that asks the
            // system runs in the boundary.
            let low = crate::ffi_boundary_abi::guarded(None, stack_low);
            limit.set(low.map_or(1, |low| low.saturating_add(STACK_MARGIN)));
        }
        limit.get()
    });
    i32::from((frame as usize).saturating_sub(bytes) < limit)
}

/// Starts the count of the `bytes` BN calls may use on this program thread at
/// `entry`, an address in its first frame: whatever the system keeps above it,
/// the program has the stack it asked for. The end of the stack bounds it still.
fn begin_program_stack(entry: usize, bytes: usize) {
    PROGRAM_STACK.with(|stack| stack.set(Some(bytes)));
    let end = stack_low().map_or(1, |low| low.saturating_add(STACK_MARGIN));
    LIMIT.with(|limit| limit.set(entry.saturating_sub(bytes).max(end)));
}

/// The stack of `Start` and of each task. An invalid configuration gives the
/// default: the policy check of the program reports it before `Start`.
fn program_stack_bytes() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        crate::policy::load_startup().map_or(
            bn_core_config::DEFAULT_PROGRAM_STACK_BYTES,
            |(config, ..)| config.program_stack_bytes,
        )
    })
}

/// The stack BN calls may use on the running thread, when it is a program
/// thread ([`spawn_program_thread`]).
#[must_use]
pub fn program_stack() -> Option<usize> {
    PROGRAM_STACK.with(Cell::get)
}

/// Runs `run` on a new thread whose BN calls may use `program.stack_bytes`
/// (0.7.md, "Program stack"): that of `Start` and those of the tasks, under `bni`
/// and in a compiled program.
///
/// # Errors
///
/// The system's error when the thread cannot be created.
pub fn spawn_program_thread<T: Send + 'static>(
    name: String,
    run: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
    let bytes = program_stack_bytes();
    std::thread::Builder::new()
        .name(name)
        .stack_size(
            bytes
                .saturating_add(PROGRAM_STACK_MARGIN)
                .saturating_add(THREAD_STORAGE.load(Ordering::Relaxed)),
        )
        .spawn(move || {
            let entry = 0_u8;
            begin_program_stack(std::ptr::addr_of!(entry) as usize, bytes);
            run()
        })
}

/// Runs `start`, the whole compiled program, on a program thread and gives its
/// exit status. The stack of the first thread is the choice of the system.
/// `thread_storage` is the size of the thread-local globals of the program.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_program_run(
    start: extern "C" fn(i32, *mut c_void) -> i32,
    count: i32,
    arguments: *mut c_void,
    thread_storage: usize,
) -> i32 {
    crate::ffi_boundary_abi::guarded(PROGRAM_NOT_RUN, || {
        THREAD_STORAGE.store(thread_storage, Ordering::Relaxed);
        let arguments = AtomicPtr::new(arguments);
        let run = move || start(count, arguments.into_inner());
        match spawn_program_thread("bn-start".into(), run) {
            Ok(program) => program.join().unwrap_or(PROGRAM_NOT_RUN),
            Err(error) => {
                let values: [(&str, &dyn std::fmt::Display); 1] = [("error", &error)];
                let text = bn_catalog::fill("memory", "program.thread_refused", &values);
                crate::trap_abi::write_report(&text);
                PROGRAM_NOT_RUN
            }
        }
    })
}

/// The lowest address of the running thread's stack.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // Operating-system calls on the current thread.
fn stack_low() -> Option<usize> {
    // SAFETY: returns the calling thread's id and touches no memory.
    let thread = unsafe { libc::pthread_self() };
    // SAFETY: reads an attribute of the calling thread, alive for this call.
    let top = unsafe { libc::pthread_get_stackaddr_np(thread) } as usize;
    // SAFETY: as above.
    let size = unsafe { libc::pthread_get_stacksize_np(thread) };
    top.checked_sub(size)
}

/// The lowest address of the running thread's stack.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // Operating-system calls on the current thread.
fn stack_low() -> Option<usize> {
    let mut attributes = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
    let mut address = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: returns the calling thread's id and touches no memory.
    let thread = unsafe { libc::pthread_self() };
    // SAFETY: initializes `attributes` for the calling thread when it returns
    // 0; only then are they read and destroyed.
    if unsafe { libc::pthread_getattr_np(thread, attributes.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: `attributes` was initialized above; the out pointers are live
    // locals.
    let read = unsafe {
        libc::pthread_attr_getstack(attributes.as_ptr(), &raw mut address, &raw mut size)
    };
    // SAFETY: destroys the attributes initialized above, once.
    unsafe { libc::pthread_attr_destroy(attributes.as_mut_ptr()) };
    (read == 0).then_some(address as usize)
}

/// The lowest address of the running thread's stack.
#[cfg(windows)]
#[allow(unsafe_code)] // Operating-system call on the current thread.
fn stack_low() -> Option<usize> {
    // SAFETY: the foreign signature matches the C or system function this module calls.
    unsafe extern "system" {
        fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    }
    let (mut low, mut high) = (0_usize, 0_usize);
    // SAFETY: kernel32 writes the calling thread's stack bounds into the two
    // locals, which outlive the call.
    unsafe { GetCurrentThreadStackLimits(&raw mut low, &raw mut high) };
    (low != 0).then_some(low)
}

/// Unknown bounds (other targets): the check never trips.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn stack_low() -> Option<usize> {
    None
}

// The queue that keeps the release of a long chain of objects on the stack of
// one (`release_queue_abi`): the entries emitted code calls.

/// See `release_queue_abi::open`.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_release_open() -> u64 {
    crate::release_queue_abi::open()
}

/// See `release_queue_abi::defer`.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_release_defer(
    step: Option<crate::release_queue_abi::Step>,
    payload: *mut c_void,
    line: u32,
    column: u32,
) {
    crate::release_queue_abi::defer(step, payload, line, column);
}

/// See `release_queue_abi::close`.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_release_close(from: u64) -> i64 {
    crate::release_queue_abi::close(from)
}

/// See `release_queue_abi::drain`.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_release_drain(from: i64) {
    crate::release_queue_abi::drain(from);
}

#[cfg(test)]
#[path = "stack_abi_tests.rs"]
mod tests;
