#![allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI exports validate nullable out-pointers.
#![allow(clippy::single_match_else)]
#![allow(clippy::cast_precision_loss)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::must_use_candidate)]
// Random conversion intentionally uses the 53-bit mantissa.
// C ABI branches keep success/error writes symmetric.

// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Compiled-program runtime for HOST providers.
//!
//! Interpreter and native `bn build` binaries share these implementations.
//! LLVM emits calls to the `bn_rt_*` C ABI; `bni run` uses the Rust API.

#![allow(
    unreachable_pub,
    clippy::allow_attributes_without_reason,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    clippy::expect_used,
    clippy::panic,
    reason = "third-tier lint"
)]

use std::{
    ffi::c_char,
    io::{self, Write},
    sync::atomic::{AtomicU64, Ordering},
};

pub mod arc;
pub mod arc_abi;
pub mod civil;
mod clock;
mod console;
mod copy_end_abi;
pub mod cpu;
pub mod env;
pub mod error_abi;
mod exec;
pub mod ffi_boundary_abi;
pub mod file;
pub mod file_abi;
mod file_error;
pub mod handle_table_abi;
pub mod host_abi;
pub mod host_table_abi;
pub mod keyboard_abi;
pub mod library_stop_abi;
mod stack_abi;
#[cfg(feature = "net")]
pub use bn_core_net as net;
#[cfg(feature = "net")]
mod net_abi;
#[cfg(feature = "net")]
pub use net_abi::neighbor_of;
pub mod policy;
mod release_queue_abi;
pub mod secure_fs;
mod socket_quota_abi;
pub mod static_file;
pub mod string;
pub mod task_abi;
mod terminal;
pub mod text_abi;
pub mod trap_abi;
mod vector_abi;

pub use console::{
    StandardStream, bn_rt_print_begin, bn_rt_print_byte, bn_rt_print_class, bn_rt_print_cstr,
    bn_rt_print_end, bn_rt_print_int, bn_rt_print_uint, libc_fflush, libc_write_stdout,
    report_lost_output, write_print_bytes,
};
pub use console::{cannot_read_input, cannot_write_output};
pub use host_abi::{
    bn_abi_adopt_report, bn_abi_program_context, bn_abi_program_context_init,
    bn_abi_program_context_owner, bn_abi_verify_layout, bn_report_clear, bn_report_set,
};
pub use stack_abi::{bn_rt_program_run, bn_rt_stack_check, program_stack, spawn_program_thread};
pub use string::c_string;
pub use vector_abi::{
    Row, bn_rt_vector_dimensions, bn_rt_vector_gather, bn_rt_vector_nest, bn_rt_vector_store,
};

pub use bn_core_fs::FsEntryPolicy;
pub use console::{
    ConsoleError, ConsoleSession, MAX_PENDING_CONSOLE_BYTES, MAX_RGB_COLOR, beep, cls,
    flush_process_console, num_cols, num_rows, print_at, restore_process_console,
};
pub use error_abi::{
    bn_rt_error_code, bn_rt_error_field, bn_rt_error_print, bn_rt_error_take, bn_rt_error_wrap,
    bn_rt_start_error, set_error, set_error_report, take_error_report,
};
pub use exec::*;
pub use file_abi::*;
pub use host_abi::bn_rt_policy_init;
#[cfg(feature = "net")]
pub use net::{
    Address as NetAddress, AddressesHandle, NeighborError, PingError, PingReply, ReverseError,
    neighbor, ping, reverse_timeout,
};
#[cfg(feature = "net")]
pub use net_abi::*;
pub use policy::{FsPolicy, POLICY_FILESYSTEM, POLICY_NET, Policy, bn_rt_policy_check};
pub use task_abi::*;
pub use text_abi::*;
pub use trap_abi::*;

pub use civil::format_rfc3339;
pub use clock::{monotonic_ns, timestamp_ms, timestamp_ms_from};

/// The call-boundary policy re-check denied `capability` (host-traits.md).
fn denied(capability: &str) {
    trap_abi::record_failure(RuntimeFailure {
        code: "EXECUTION_POLICY_DENIED",
        facts: vec![(
            "detail",
            format!("{capability} is denied by execution policy"),
        )],
    });
}

fn emit_console_error(error: &ConsoleError) {
    trap_abi::record_failure(error.failure());
}

struct LibcStdout;

impl Write for LibcStdout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        write_print_bytes(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        libc_fflush()
    }
}

#[allow(unsafe_code)] // C ABI: read a Basic Next STRING pointer using header length.
pub fn c_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    let bytes = crate::string::slice_from_raw(ptr)?;
    std::str::from_utf8(bytes).ok()
}

/// Why `HOST.NumProcs` has no count: the message and the cause of its `Error`.
pub type NoProcessorCount = (String, String);

/// `HOST.NumProcs` of both backends: the logical processors this process may use,
/// as the system answered first. Linux reads files of the system for each answer.
///
/// # Errors
///
/// The system gives no count, or one that `INTEGER` does not hold.
pub fn processor_count() -> Result<i32, NoProcessorCount> {
    static FIRST: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    first_processor_count(&FIRST, std::thread::available_parallelism)
}

fn first_processor_count(
    first: &std::sync::OnceLock<i32>,
    ask: impl FnOnce() -> std::io::Result<std::num::NonZeroUsize>,
) -> Result<i32, NoProcessorCount> {
    if let Some(count) = first.get() {
        return Ok(*count);
    }
    let count = ask().map_err(|error| {
        let message = bn_catalog::fill("modules", "num_procs.unavailable", &[("cause", &error)]);
        (message, error.to_string())
    })?;
    let count = i32::try_from(count.get()).map_err(|_| {
        let cause = bn_catalog::text("frontend", "msg.integer_overflow_cause");
        (
            bn_catalog::text("modules", "num_procs.too_many").to_owned(),
            cause.to_owned(),
        )
    })?;
    Ok(*first.get_or_init(|| count))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.NumProcs.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_host_num_procs(out: *mut i32) -> i32 {
    crate::ffi_boundary_abi::guarded_or_report(1, || {
        let count = match processor_count() {
            Ok(count) => count,
            Err((message, cause)) => {
                let operation = bn_catalog::text("modules", "capability.num_procs");
                set_error_report(1, operation, message, cause);
                return 1;
            }
        };
        if !out.is_null() {
            // SAFETY: the pointer was checked non-null and points at a writable slot the caller allocated.
            unsafe { *out = count };
        }
        0
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Clock.Now.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_clock_now() -> i64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !policy::allows(policy::POLICY_CLOCK) {
            denied("HOST.Clock");
            return -1;
        }
        timestamp_ms()
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Clock.Timer.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_clock_timer() -> i64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !policy::allows(policy::POLICY_CLOCK) {
            denied("HOST.Clock");
            return -1;
        }
        monotonic_ns()
    })
}

static COMPILED_RANDOM_STATE: AtomicU64 = AtomicU64::new(0);

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Random.Seed.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_random_seed(seed: i64) -> i32 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !policy::allows(policy::POLICY_RANDOM) {
            denied("HOST.Random");
            return 2;
        }
        COMPILED_RANDOM_STATE.store(bn_types::random::seed_state(seed), Ordering::Relaxed);
        0
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Random.Random.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_random_next() -> f64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !policy::allows(policy::POLICY_RANDOM) {
            denied("HOST.Random");
            return f64::NAN;
        }
        let mut current = COMPILED_RANDOM_STATE.load(Ordering::Relaxed);
        if current == 0 {
            let initial = (monotonic_ns().cast_unsigned() ^ u64::from(std::process::id())).max(1);
            if let Err(observed) = COMPILED_RANDOM_STATE.compare_exchange(
                0,
                initial,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                current = observed;
            } else {
                current = initial;
            }
        }
        loop {
            let next = bn_types::random::next_state(current);
            match COMPILED_RANDOM_STATE.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return bn_types::random::unit_interval(next),
                Err(observed) => current = observed,
            }
        }
    })
}

fn console_status(result: Result<(), ConsoleError>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            emit_console_error(&error);
            1
        }
    }
}

fn console_print_at_abi(column: i32, row: i32, text: *const c_char, color: Option<u32>) -> i32 {
    if !policy::allows(policy::POLICY_CONSOLE) {
        denied(bn_catalog::console::CAPABILITY_CONSOLE);
        return 2;
    }
    let Some(text) = c_str(text) else {
        trap_abi::record_failure(RuntimeFailure {
            code: "TYPE_MISMATCH",
            facts: vec![
                ("expected", "STRING".into()),
                ("actual", "text that is not UTF-8".into()),
                ("context", "HOST.Console.PrintAt".into()),
            ],
        });
        return 1;
    };
    let result = console::with_process_console_bounded(|session, pending| {
        session.print_at(pending, i128::from(column), i128::from(row), text, color)
    });
    console_status(result)
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.Cls.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_cls() -> i32 {
    console_status_call(|session, pending| session.cls(pending))
}

fn console_status_call(
    action: impl FnOnce(&mut console::ConsoleSession, &mut Vec<u8>) -> Result<(), ConsoleError>
    + std::panic::UnwindSafe,
) -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        if !policy::allows(policy::POLICY_CONSOLE) {
            denied(bn_catalog::console::CAPABILITY_CONSOLE);
            return 2;
        }
        let result = console::with_process_console_bounded(action);
        console_status(result)
    })
}

fn console_i32_call(
    action: impl FnOnce() -> Result<i32, ConsoleError> + std::panic::UnwindSafe,
) -> i32 {
    crate::ffi_boundary_abi::guarded(-1, || {
        if !policy::allows(policy::POLICY_CONSOLE) {
            denied(bn_catalog::console::CAPABILITY_CONSOLE);
            return -2;
        }
        match action() {
            Ok(value) => value,
            Err(error) => {
                emit_console_error(&error);
                -1
            }
        }
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.Cls(color).
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_cls_color(color: u32) -> i32 {
    console_status_call(|session, pending| session.cls_color(pending, color))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.Beep.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_beep() -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        if !policy::allows(policy::POLICY_CONSOLE) {
            denied(bn_catalog::console::CAPABILITY_CONSOLE);
            return 2;
        }
        let queued = console::with_process_console(|session, pending| session.beep(pending));
        if let Err(error) = queued {
            return console_status(Err(error));
        }
        console_status(flush_process_console())
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.PrintAt.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_print_at(column: i32, row: i32, text: *const c_char) -> i32 {
    crate::ffi_boundary_abi::guarded(1, || console_print_at_abi(column, row, text, None))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.PrintAt(..., color).
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_print_at_color(
    column: i32,
    row: i32,
    text: *const c_char,
    color: u32,
) -> i32 {
    crate::ffi_boundary_abi::guarded(1, || console_print_at_abi(column, row, text, Some(color)))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.HideCursor.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_hide_cursor() -> i32 {
    console_status_call(|session, pending| session.hide_cursor(pending))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.ShowCursor.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_show_cursor() -> i32 {
    console_status_call(|session, pending| session.show_cursor(pending))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.Flush.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_flush() -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        if !policy::allows(policy::POLICY_CONSOLE) {
            denied(bn_catalog::console::CAPABILITY_CONSOLE);
            return 2;
        }
        console_status(flush_process_console())
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.SetForeground.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_set_foreground(color: u32) -> i32 {
    console_status_call(|session, pending| session.set_foreground(pending, color))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.NumColors.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_num_colors() -> i32 {
    console_i32_call(|| console::with_process_console(|session, _| session.num_colors()))
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.ReadAt.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_read_at(column: i32, row: i32, out: *mut *mut c_char) -> i32 {
    crate::ffi_boundary_abi::guarded(1, || {
        if out.is_null() || !out.is_aligned() {
            emit_console_error(&ConsoleError::Unavailable(
                bn_catalog::console::ERR_INVALID_OUT_SLOT,
            ));
            return 1;
        }
        // SAFETY: `out` is checked non-null and aligned, pointing at caller-allocated slot.
        unsafe { *out = std::ptr::null_mut() };
        if !policy::allows(policy::POLICY_CONSOLE) {
            denied(bn_catalog::console::CAPABILITY_CONSOLE);
            return 2;
        }
        let result = console::with_process_console(|session, _| {
            session.read_at(i128::from(column), i128::from(row))
        });
        match result {
            Ok(ch) => {
                let ptr = string::c_string_from_bytes(ch.as_bytes());
                if ptr.is_null() {
                    emit_console_error(&ConsoleError::Unavailable(
                        bn_catalog::console::ERR_CONSOLE_OUT_OF_MEMORY,
                    ));
                    return 1;
                }
                // SAFETY: `out` is non-null and `ptr` is an owned BN STRING.
                unsafe { *out = ptr };
                0
            }
            Err(error) => {
                emit_console_error(&error);
                1
            }
        }
    })
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.NumCols.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_num_cols() -> i32 {
    console_i32_call(num_cols)
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_date(days: i32) {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        let _ = LibcStdout.write_all(civil::format_date(days).as_bytes());
    });
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_time(millis: i32) {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        let _ =
            LibcStdout.write_all(civil::format_time(u32::try_from(millis).unwrap_or(0)).as_bytes());
    });
}

#[allow(unsafe_code)] // C ABI export for LLVM-emitted HOST.Console.NumRows.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_console_num_rows() -> i32 {
    console_i32_call(num_rows)
}

/// Reads a regular file under the process filesystem policy across FFI boundaries.
/// Status codes: `0` = ok, `1` = not found, `2` = forbidden, `3` = too large, `4` = I/O error.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_static_file_read_under_policy(
    path_ptr: *const u8,
    path_len: usize,
    max_bytes: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
    out_mtime: *mut u64,
    err_ptr: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> i32 {
    crate::ffi_boundary_abi::guarded(4, || {
        if path_ptr.is_null() {
            return 1;
        }
        // SAFETY: `path_ptr` was checked non-null and holds `path_len` bytes from the caller.
        let path_bytes = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
        let Ok(path_text) = std::str::from_utf8(path_bytes) else {
            return 1;
        };
        match static_file::read_under_policy(std::path::Path::new(path_text), max_bytes) {
            Ok(file) => {
                if !out_mtime.is_null() {
                    // SAFETY: `out_mtime` was checked non-null and is caller-owned.
                    unsafe { out_mtime.write(file.mtime_secs) };
                }
                let len = file.bytes.len();
                let raw = if len == 0 {
                    std::ptr::null_mut()
                } else {
                    Box::into_raw(file.bytes.into_boxed_slice()).cast::<u8>()
                };
                if !out_ptr.is_null() {
                    // SAFETY: `out_ptr` was checked non-null and is caller-owned.
                    unsafe { out_ptr.write(raw) };
                }
                if !out_len.is_null() {
                    // SAFETY: `out_len` was checked non-null and is caller-owned.
                    unsafe { out_len.write(len) };
                }
                0
            }
            Err(static_file::StaticReadError::NotFound) => 1,
            Err(static_file::StaticReadError::Forbidden) => 2,
            Err(static_file::StaticReadError::TooLarge) => 3,
            Err(static_file::StaticReadError::Io(message)) => {
                let bytes = message.as_bytes();
                let count = bytes.len().min(err_cap);
                if !err_ptr.is_null() && count > 0 {
                    // SAFETY: `err_ptr` holds at least `err_cap >= count` writable bytes.
                    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), err_ptr, count) };
                }
                if !err_len.is_null() {
                    // SAFETY: `err_len` was checked non-null and is caller-owned.
                    unsafe { err_len.write(count) };
                }
                4
            }
        }
    })
}

/// Frees a byte buffer returned by [`bn_rt_static_file_read_under_policy`].
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_static_file_free(ptr: *mut u8, len: usize) {
    crate::ffi_boundary_abi::guarded((), || {
        if !ptr.is_null() && len > 0 {
            let slice = std::ptr::slice_from_raw_parts_mut(ptr, len);
            // SAFETY: `(ptr, len)` was allocated via `Box<[u8]>::into_raw` in
            // `bn_rt_static_file_read_under_policy` and has not yet been freed.
            drop(unsafe { Box::from_raw(slice) });
        }
    });
}

#[allow(unsafe_code)] // Validated out-slot write inside guarded C ABI helper.
fn keyboard_i32_call(
    operation: &str,
    out: *mut i32,
    call: impl FnOnce() -> Result<i32, keyboard_abi::KeyboardError> + std::panic::UnwindSafe,
) -> i32 {
    ffi_boundary_abi::guarded(1, || {
        crate::error_abi::clear_error_report();
        if out.is_null() || !out.is_aligned() {
            set_error_report(
                bn_types::error_codes::keyboard::IO_ERROR,
                operation,
                bn_catalog::console::ERR_INVALID_OUT_SLOT,
                "",
            );
            return 1;
        }
        // SAFETY: `out` is validated non-null and aligned for `i32`.
        unsafe { out.write(0) };
        keyboard_status(operation, || {
            let value = call()?;
            // SAFETY: `out` is validated non-null and aligned for `i32`.
            unsafe { out.write(value) };
            Ok(())
        })
    })
}

/// The policy check, the call and its error report shared by every
/// `HOST.Keyboard` export: `0` on success, `1` with the error recorded.
fn keyboard_status(
    operation: &str,
    call: impl FnOnce() -> Result<(), keyboard_abi::KeyboardError>,
) -> i32 {
    if !policy::allows(policy::POLICY_KEYBOARD) {
        let err = keyboard_abi::KeyboardError::policy_denied();
        set_error_report(err.code, operation, &err.message, &err.cause);
        return 1;
    }
    match call() {
        Ok(()) => 0,
        Err(err) => {
            set_error_report(err.code, operation, &err.message, &err.cause);
            1
        }
    }
}

/// Checks whether at least one key is pending in the `HOST.Keyboard` queue.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_keyboard_key_available(out: *mut i32) -> i32 {
    keyboard_i32_call(bn_catalog::keyboard::OP_KEY_AVAILABLE, out, || {
        keyboard_abi::keyboard_key_available().map(i32::from)
    })
}

/// Removes and returns the next key code from the `HOST.Keyboard` queue (`0` if empty).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_keyboard_poll_key(out: *mut i32) -> i32 {
    keyboard_i32_call(
        bn_catalog::keyboard::OP_POLL_KEY,
        out,
        keyboard_abi::keyboard_poll_key,
    )
}

/// Queries whether key `code` is currently held down (`Error(UNSUPPORTED)` if key-up unavailable).
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_keyboard_is_down(code: i32, out: *mut i32) -> i32 {
    keyboard_i32_call(bn_catalog::keyboard::OP_IS_DOWN, out, || {
        keyboard_abi::keyboard_is_down(code).map(i32::from)
    })
}

/// Discards all pending unread keys from the `HOST.Keyboard` queue.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_keyboard_flush() -> i32 {
    ffi_boundary_abi::guarded(1, || {
        crate::error_abi::clear_error_report();
        keyboard_status(bn_catalog::keyboard::OP_FLUSH, keyboard_abi::keyboard_flush)
    })
}

/// Held by a network test: serializes the tests that open sockets and keeps
/// the process-wide policy unrestricted for the whole test, so no policy test
/// can deny `HOST.Net` in the middle of it.
#[cfg(test)]
pub(crate) struct NetworkTestGuard {
    // Dropped in declaration order: the policy is restored before the next
    // network test may start. Held, not read.
    _policy: policy::PolicyTestGuard,
    _network: std::sync::MutexGuard<'static, ()>,
}

/// Lock order: the network lock, then the policy lock. No test takes them
/// the other way round.
#[cfg(test)]
pub(crate) fn network_test_lock() -> NetworkTestGuard {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let network = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        // One environment-level bind failure must not turn every later,
        // independent network test into a mutex-poison cascade.
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    NetworkTestGuard {
        _policy: policy::reset_for_tests(),
        _network: network,
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
