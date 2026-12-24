// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! C ABI of the ARC core (`arc`) for `bnc`: one core per module copy, as in
//! `bni` — the program's on its main thread, and a fresh one for each `ASYNC`
//! task ([`run_in_fresh_core`]). A copy shares no object with another
//! (`0.7.md`, "Isolation and conformance"), so every operation on an object
//! runs on the thread whose core counts it, and no lock is needed; an
//! operation from another thread finds no live object and reports a broken
//! invariant. Every function takes and returns plain integers (an object id
//! is one `u64`), so none dereferences a pointer except the class name
//! `bn_rt_arc_register` reads. `bn_rt_arc_dump` and `bn_rt_arc_info` are for
//! debuggers (`expr bn_rt_arc_dump()` in `lldb`, `call bn_rt_arc_dump()` in
//! `gdb`) and show the core of the thread they run on.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_char, c_void};
use std::io::Write as _;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Once, OnceLock};

use crate::arc::{ArcCore, ArcError, LibraryDestructor, ObjectId, ObjectInfo, Site, trace_enabled};
use crate::trap_abi::{RuntimeFailure, record_failure};

struct ThreadCore {
    core: RefCell<ArcCore>,
    static_refs: RefCell<HashMap<u64, u64>>,
    accounted_visits: RefCell<BTreeSet<u64>>,
    live_boxes: RefCell<BTreeSet<usize>>,
}

pub(crate) const INVALID_IR_CODE: &str = "INVALID_IR";

impl ThreadCore {
    /// Returns live objects whose strong counts are not accounted for by
    /// `STATIC` roots. Always checks library objects; when `all_domains` is
    /// true (enabled via `BN_ARC_VERIFY=1`), checks all `ArcCore` domains
    /// (classes, pointer regions, and library objects).
    fn unaccounted_live_objects(&self, all_domains: bool) -> Vec<ObjectInfo> {
        let Ok(core) = self.core.try_borrow() else {
            return Vec::new();
        };
        let Ok(statics) = self.static_refs.try_borrow() else {
            return Vec::new();
        };
        let candidates = if all_domains {
            core.snapshot()
        } else {
            core.live_library_objects()
        };
        candidates
            .into_iter()
            .filter(|info| {
                let accounted = statics.get(&info.id.bits()).copied().unwrap_or(0);
                info.strong != accounted
            })
            .collect()
    }

    /// Returns the number of boxed native aggregates still live on this thread.
    fn live_box_count(&self) -> usize {
        self.live_boxes.try_borrow().map_or(0, |boxes| boxes.len())
    }

    /// Ends the process with `INVALID_IR` when a tracked object of this
    /// core has strong references unaccounted for by `STATIC` roots.
    #[allow(
        unsafe_code,
        reason = "exits non-zero if tracked objects remain live at teardown"
    )]
    fn report_live_library_objects(&self) {
        if crate::trap_abi::has_trapped() {
            return;
        }
        let all_domains = trace_enabled(
            std::env::var(bn_catalog::text("memory", "arc.verify_env"))
                .ok()
                .as_deref(),
        );
        let live = self.unaccounted_live_objects(all_domains);
        let leaked_boxes = if all_domains {
            self.live_box_count()
        } else {
            0
        };
        if !live.is_empty() || leaked_boxes > 0 {
            for info in &live {
                crate::trap_abi::write_failure(&RuntimeFailure {
                    code: INVALID_IR_CODE,
                    facts: vec![(
                        "detail",
                        format!("{}{} strong={}", info.class, info.id, info.strong),
                    )],
                });
            }
            if leaked_boxes > 0 {
                crate::trap_abi::write_failure(&RuntimeFailure {
                    code: INVALID_IR_CODE,
                    facts: vec![(
                        "detail",
                        bn_catalog::fill(
                            "memory",
                            "arc.boxed_live_count",
                            &[("leaked_boxes", &leaked_boxes)],
                        ),
                    )],
                });
            }
            let _ = crate::libc_fflush();
            // SAFETY: exits immediately at teardown when tracked objects leaked.
            unsafe { libc::_exit(1) };
        }
    }
}

impl Drop for ThreadCore {
    fn drop(&mut self) {
        self.report_live_library_objects();
    }
}

/// The check of the exiting thread's core, run by `exit`: a thread-local
/// destructor of the main thread does not run at process exit on every
/// platform (Windows), so the end of `Start` is checked here too. A second
/// check (the destructor where it runs) finds the same state.
extern "C" fn report_live_library_objects_at_exit() {
    let _ = CORE.try_with(ThreadCore::report_live_library_objects);
}

/// Registers [`report_live_library_objects_at_exit`] once per process.
#[allow(unsafe_code, reason = "registers an exit handler; no safe API")]
fn register_exit_check() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: the handler is a plain `extern "C" fn` with no arguments
        // that lives for the whole process.
        unsafe { libc::atexit(report_live_library_objects_at_exit) };
    });
}

thread_local! {
    /// The core of the module copy that runs on this thread.
    static CORE: ThreadCore = ThreadCore {
        core: RefCell::new(new_core()),
        static_refs: RefCell::new(HashMap::new()),
        accounted_visits: RefCell::new(BTreeSet::new()),
        live_boxes: RefCell::new(BTreeSet::new()),
    };
}

#[path = "arc_abi/account.rs"]
mod account;

#[allow(
    unsafe_code,
    reason = "C ABI export for bounded STATIC accounting work"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_account_push(
    object: *mut c_void,
    visitor: Option<account::AccountVisitor>,
) {
    if !matches!(catch_unwind(|| account::push(object, visitor)), Ok(true)) {
        account::abort_pending();
    }
}

#[allow(unsafe_code, reason = "C ABI export for iterative STATIC accounting")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_account_drain() {
    if !matches!(catch_unwind(account::drain), Ok(true)) {
        account::abort_pending();
    }
}

/// Each core owns a disjoint 16-bit slice of the 32-bit generation space
/// (`(core_tag << 16) | 1..=0xFFFF`). Slots retire permanently at the top of
/// their core's partition, so generations never wrap into another core's range.
const CORE_GENERATION_BITS: u32 = 16;
const CORE_GENERATION_MASK: u32 = (1 << CORE_GENERATION_BITS) - 1;

/// An empty core that writes the `BN_ARC_TRACE` lines when asked to. Its
/// slots use a generation partition disjoint from every other core's.
fn new_core() -> ArcCore {
    static TRACE: OnceLock<bool> = OnceLock::new();
    static CORES: AtomicU32 = AtomicU32::new(0);
    register_exit_check();
    let core_index = CORES.fetch_add(1, Ordering::Relaxed);
    let prefix = (core_index & CORE_GENERATION_MASK) << CORE_GENERATION_BITS;
    let first = prefix | 1;
    let max = prefix | CORE_GENERATION_MASK;
    let mut core = ArcCore::with_generation_range(first, max);
    core.set_trace(
        *TRACE.get_or_init(|| trace_enabled(std::env::var("BN_ARC_TRACE").ok().as_deref())),
    );
    core
}

/// Runs `operation` on this thread's core, returning `None` when thread-local
/// storage is tearing down or the core is already mutably borrowed (reentry).
fn try_with_core<R>(operation: impl FnOnce(&mut ArcCore) -> R) -> Option<R> {
    CORE.try_with(|thread| {
        thread
            .core
            .try_borrow_mut()
            .ok()
            .map(|mut core| operation(&mut core))
    })
    .ok()
    .flatten()
}

/// Runs `operation` on this thread's core for internal tests and helpers where
/// the core is known to be available.
#[cfg(test)]
fn with_core<R>(operation: impl FnOnce(&mut ArcCore) -> R) -> R {
    try_with_core(operation).expect("ARC core available in test")
}

fn record_invalid_arc(detail: impl Into<String>) {
    record_failure(RuntimeFailure {
        code: INVALID_IR_CODE,
        facts: vec![("detail", detail.into())],
    });
}

/// Records an `INVALID_IR` failure when an ABI call cannot access the thread's
/// ARC core due to thread teardown or reentrant borrowing.
fn report_core_unavailable() {
    record_invalid_arc(bn_catalog::text("memory", "arc.core_unavailable"));
}

/// Records one strong reference to library object `id` held by a `STATIC`
/// field at normal program exit, so the exit verifier accepts live `STATIC`
/// roots without masking leaks (`0.7.md`, "Isolation and conformance").
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_account_static(id: u64) {
    let _ = catch_unwind(|| {
        if id == 0 {
            return;
        }
        let _ = CORE.try_with(|thread| {
            if let Ok(mut refs) = thread.static_refs.try_borrow_mut() {
                let count = refs.entry(id).or_insert(0);
                *count = count.saturating_add(1);
            }
        });
    });
}

/// Marks object `id` as visited during exit-time `STATIC` accounting. Returns
/// `1` on the first visit and `0` if `id` is `0`, already visited, or the
/// thread core is unavailable, bounding traversal over cyclic object graphs.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_account_visit(id: u64) -> i32 {
    catch_unwind(|| {
        if id == 0 {
            return 0;
        }
        CORE.try_with(|thread| {
            thread
                .accounted_visits
                .try_borrow_mut()
                .ok()
                .map_or(0, |mut visits| i32::from(visits.insert(id)))
        })
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

fn site(line: u32, column: u32) -> Site {
    Site { line, column }
}

/// Records the failure for the caller to report before resuming ownership operations.
fn report_arc_failure(error: ArcError) {
    record_failure(RuntimeFailure {
        code: match error {
            ArcError::Destroying(_) => bn_catalog::text("memory", "arc.destroying_code"),
            ArcError::NotAlive(_) => INVALID_IR_CODE,
            ArcError::RetainOverflow(_) => bn_catalog::text("memory", "arc.retain_overflow_code"),
            ArcError::SlotsExhausted => bn_catalog::text("memory", "allocation.too_large_code"),
        },
        facts: vec![("detail", error.to_string())],
    });
}

/// Registers a new object of class `class` (a bounded NUL-terminated name) at
/// `object` with one strong reference; returns its id. Traps and exits non-zero
/// if the slot table is exhausted or the thread core is unavailable, because
/// emitted native code stores the returned id directly in the object header.
#[allow(unsafe_code)] // C ABI export; reads bounded class name.
#[expect(
    clippy::exit,
    reason = "registration failure traps immediately rather than storing id 0 in a live object"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_register(
    class: *const c_char,
    object: *mut c_void,
    line: u32,
    column: u32,
) -> u64 {
    let result = catch_unwind(|| {
        // SAFETY: emitted code passes a `'static` NUL-terminated class-name
        // constant (`@.bn_cls_*`).
        let Some(class) = (unsafe { bn_abi::bounded_static_str(class) }) else {
            record_invalid_arc(bn_catalog::text("memory", "arc.invalid_class_pointer"));
            abort_recorded_failure();
        };
        let Ok(address) = u64::try_from(object.expose_provenance()) else {
            report_core_unavailable();
            abort_recorded_failure();
        };
        let Some(registered) = try_with_core(|core| {
            core.try_register_borrowed(Cow::Borrowed(class), address, site(line, column))
        }) else {
            report_core_unavailable();
            abort_recorded_failure();
        };
        match registered {
            Ok(id) => id.bits(),
            Err(error) => {
                report_arc_failure(error);
                abort_recorded_failure();
            }
        }
    });
    match result {
        Ok(id) => id,
        Err(_) => std::process::exit(1),
    }
}

#[expect(
    clippy::exit,
    reason = "a runtime trap ends the program with the recorded diagnostic"
)]
fn abort_recorded_failure() -> ! {
    crate::trap_abi::mark_trapped();
    crate::trap_abi::bn_rt_trap_report_failure(std::ptr::null());
    std::process::exit(1);
}

/// Traps immediately when a non-ArcCore runtime handle's reference count
/// overflows `usize::MAX`, preventing premature release after saturation.
pub(crate) fn abort_retain_overflow() -> ! {
    record_failure(RuntimeFailure {
        code: bn_catalog::text("memory", "arc.retain_overflow_code"),
        facts: vec![(
            "detail",
            bn_catalog::text("memory", "arc.runtime_retain_overflow").to_owned(),
        )],
    });
    abort_recorded_failure();
}

/// Registers a library payload of `class` with its `destructor` in this
/// thread's ARC core and returns its non-zero handle (`0` if `class` is null,
/// empty, unterminated, not UTF-8, or if slots are exhausted).
/// Runtime-internal: the task handles call it with a C class name; no
/// emitted code or library does, so it is not a C export.
#[allow(unsafe_code)] // Reads a bounded class name.
pub(crate) fn bn_rt_arc_register_library(
    class: *const c_char,
    payload: *mut c_void,
    destructor: Option<LibraryDestructor>,
) -> u64 {
    catch_unwind(|| {
        // SAFETY: library callers pass a NUL-terminated C string for `class`.
        let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
            return 0;
        };
        let Ok(address) = u64::try_from(payload.expose_provenance()) else {
            report_core_unavailable();
            return 0;
        };
        register_library(class, address, destructor)
    })
    .unwrap_or(0)
}

/// Registers the payload at `address` of `class` in this thread's ARC core:
/// its handle, or `0` after recording the failure. Shared by the exported
/// entry and the program's host table.
pub(crate) fn register_library(
    class: String,
    address: u64,
    destructor: Option<LibraryDestructor>,
) -> u64 {
    let Some(result) = try_with_core(|core| {
        core.try_register_library(Cow::Owned(class), address, destructor, site(0, 0))
    }) else {
        report_core_unavailable();
        return 0;
    };
    match result {
        Ok(id) => id.bits(),
        Err(error) => {
            report_arc_failure(error);
            0
        }
    }
}

/// The payload address of `id` when it is a live library object of `class`
/// in this thread's ARC core.
pub(crate) fn resolve_library(id: u64, class: &str) -> Option<u64> {
    try_with_core(|core| core.resolve_library(ObjectId::from_bits(id), class)).flatten()
}

/// One more holder of the library object `id` of this thread's ARC core, for
/// a task that will run on another core.
pub(crate) fn share_library(id: u64) -> Option<crate::arc::LibraryShare> {
    try_with_core(|core| core.share_library(ObjectId::from_bits(id))).flatten()
}

/// Registers the object of `share` in this thread's ARC core: its id, or `0`
/// after recording the failure.
pub(crate) fn adopt_library(share: &crate::arc::LibraryShare) -> u64 {
    match try_with_core(|core| core.adopt_library(share, site(0, 0))) {
        Some(Ok(id)) => id.bits(),
        Some(Err(error)) => {
            report_arc_failure(error);
            0
        }
        None => {
            report_core_unavailable();
            0
        }
    }
}

/// Resolves `id` of `class` to its payload pointer, or null if `id` is 0,
/// released, or belongs to another class.
/// Runtime-internal: the task handles call it with a C class name; no
/// emitted code or library does, so it is not a C export.
#[allow(unsafe_code)] // Reads a bounded class name and reconstructs the payload pointer.
pub(crate) fn bn_rt_arc_resolve_library(id: u64, class: *const c_char) -> *mut c_void {
    catch_unwind(|| {
        if id == 0 {
            return std::ptr::null_mut();
        }
        // SAFETY: caller passes a NUL-terminated C string for `class`.
        let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
            return std::ptr::null_mut();
        };
        resolve_library(id, &class).map_or(std::ptr::null_mut(), bn_abi::payload_ptr)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Compiled object-header box for a `HOST.NativeHandle` (`+0` class constant
/// `@.bn_cls_*`, `+8` core `ObjectId`), matching the 16-byte header of every
/// Basic Next `CLASS` instance.
#[repr(C)]
struct LibraryHeaderBox {
    class: *const c_char,
    id: u64,
}

/// Returns the unique 16-byte `[class_ptr, core_id]` header box for a live
/// library handle `id` in this thread's ARC core, allocating and recording it
/// on first use. Returns null when `id` is 0, not a live library handle,
/// `class` is null, the thread core is tearing down, or a subsequent call
/// passes a different `class` constant for an already-boxed handle.
///
/// Safety contract for callers: `class` must point to a `'static` NUL-terminated
/// class-name constant emitted by `bnc` (`@.bn_cls_*`); the box stores the
/// pointer for identity comparison during dispatch and never frees it.
#[allow(unsafe_code)] // C ABI export; allocates and initializes a 16-byte C header block.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_box_library(id: u64, class: *const c_char) -> *mut c_void {
    catch_unwind(|| {
        if id == 0 {
            return std::ptr::null_mut();
        }
        // SAFETY: caller passes null or a NUL-terminated C string.
        let Some(class_name) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
            return std::ptr::null_mut();
        };
        let object_id = ObjectId::from_bits(id);
        let Some(Some(box_address)) =
            try_with_core(|core| core.library_box_for_class(object_id, &class_name))
        else {
            return std::ptr::null_mut();
        };
        if box_address != 0 {
            return bn_abi::payload_ptr(box_address);
        }
        let bytes = std::mem::size_of::<LibraryHeaderBox>();
        // SAFETY: allocates one zeroed `LibraryHeaderBox` on the C heap, freed by
        // `free_object` when the owning ARC slot ends.
        let raw = unsafe { libc::calloc(1, bytes) };
        if raw.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: `raw` is non-null, properly aligned by `calloc`, and sized for
        // `LibraryHeaderBox`. `class` is a `'static` `@.bn_cls_*` constant per the
        // C ABI contract above.
        unsafe {
            raw.cast::<LibraryHeaderBox>()
                .write(LibraryHeaderBox { class, id });
        }
        let Ok(address) = u64::try_from(raw.expose_provenance()) else {
            // SAFETY: `raw` was just allocated by `calloc` above.
            unsafe { libc::free(raw) };
            return std::ptr::null_mut();
        };
        let recorded = try_with_core(|core| core.set_library_box(object_id, address, class_name))
            .is_some_and(|result| result.is_ok());
        if !recorded {
            free_object(address);
            return std::ptr::null_mut();
        }
        raw
    })
    .unwrap_or(std::ptr::null_mut())
}

/// What a weak binding holding `id` reads: the object while it is alive,
/// else null (it is gone, or its slot holds a newer object).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_address(id: u64) -> *mut c_void {
    catch_unwind(|| {
        let id = ObjectId::from_bits(id);
        let Some(address) = try_with_core(|core| core.address(id)) else {
            return std::ptr::null_mut();
        };
        bn_abi::payload_ptr(address)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// One more strong reference: `0`, or `-1` after recording the failure.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_retain(id: u64, line: u32, column: u32) -> i32 {
    catch_unwind(|| {
        let (id, at) = (ObjectId::from_bits(id), site(line, column));
        let Some(result) = try_with_core(|core| core.retain(id, at)) else {
            report_core_unavailable();
            return -1;
        };
        match result {
            Ok(_) => 0,
            Err(error) => {
                report_arc_failure(error);
                -1
            }
        }
    })
    .unwrap_or(-1)
}

/// One strong reference fewer: `1` when it was the last (destroy the
/// object), `0` otherwise (or when a library object was destroyed via its
/// registered destructor), `-1` after recording the failure.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_release(id: u64, line: u32, column: u32) -> i32 {
    catch_unwind(|| {
        let (id, at) = (ObjectId::from_bits(id), site(line, column));
        let Some(outcome) = try_with_core(|core| {
            let last = core.release(id, at)?;
            let library = if last {
                core.end_library_object_with_box(id)
            } else {
                None
            };
            Ok((last, library))
        }) else {
            report_core_unavailable();
            return -1;
        };
        match outcome {
            Ok((true, Some((destructor, payload, box_address)))) => {
                bn_abi::run_library_destructor(destructor, payload);
                if box_address != 0 {
                    free_object(box_address);
                }
                let Some(finished) = try_with_core(|core| core.finish_destroy(id)) else {
                    report_core_unavailable();
                    return -1;
                };
                if let Err(error) = finished {
                    report_arc_failure(error);
                    return -1;
                }
                0
            }
            Ok((last, _)) => i32::from(last),
            Err(error) => {
                report_arc_failure(error);
                -1
            }
        }
    })
    .unwrap_or(-1)
}

/// Allocates `bytes` (at least 1) on the C heap for native aggregate storage.
/// On size overflow or allocation failure, reports `ALLOCATION_TOO_LARGE`
/// through the defined runtime trap path and exits non-zero.
#[allow(unsafe_code)] // C ABI export; allocates via C malloc and traps on NULL.
#[expect(
    clippy::exit,
    reason = "an allocation failure trap ends the program with ALLOCATION_TOO_LARGE"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_alloc_checked(bytes: u64) -> *mut c_void {
    let result = catch_unwind(|| {
        let size = usize::try_from(bytes.max(1))
            .ok()
            .filter(|&n| isize::try_from(n).is_ok());
        let Some(size) = size else {
            abort_allocation_failed(bytes);
        };
        // SAFETY: `size` is in `1..=isize::MAX`.
        let ptr = unsafe { libc::malloc(size) };
        if ptr.is_null() {
            abort_allocation_failed(bytes);
        }
        ptr
    });
    match result {
        Ok(ptr) => ptr,
        Err(_) => std::process::exit(1),
    }
}

#[expect(
    clippy::exit,
    reason = "an allocation failure trap ends the program with ALLOCATION_TOO_LARGE"
)]
fn abort_allocation_failed(bytes: u64) -> ! {
    crate::trap_abi::mark_trapped();
    record_failure(RuntimeFailure {
        code: bn_catalog::text("memory", "allocation.too_large_code"),
        facts: vec![(
            "detail",
            bn_catalog::fill("memory", "arc.aggregate_alloc_failed", &[("bytes", &bytes)]),
        )],
    });
    crate::trap_abi::bn_rt_trap_report_failure(std::ptr::null());
    std::process::exit(1);
}

/// Allocates a refcounted boxed native aggregate `[i64 rc = 1][payload]` of
/// `bytes` (at least 8) and registers its base address in this thread's live
/// box set so subsequent retain/release calls reject forged, freed, or
/// cross-thread pointers before dereferencing memory.
#[allow(unsafe_code)] // C ABI export; allocates and initializes boxed refcount header.
#[expect(
    clippy::exit,
    reason = "boxed allocation failure traps immediately through the defined error path"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_boxed_alloc(bytes: u64) -> *mut c_void {
    let result = catch_unwind(|| {
        let total = bytes.max(8);
        let ptr = bn_rt_alloc_checked(total);
        // SAFETY: `ptr` is non-null, at least 8 bytes, and aligned for `i64`
        // (guaranteed by `libc::malloc` for allocations >= 8 bytes).
        unsafe { ptr.cast::<i64>().write(1) };
        let address = ptr.expose_provenance();
        let registered = CORE
            .try_with(|thread| {
                thread
                    .live_boxes
                    .try_borrow_mut()
                    .ok()
                    .map(|mut boxes| boxes.insert(address))
            })
            .ok()
            .flatten()
            .unwrap_or(false);
        if !registered {
            // SAFETY: `ptr` was just allocated by `bn_rt_alloc_checked`.
            unsafe { libc::free(ptr) };
            report_core_unavailable();
            abort_recorded_failure();
        }
        ptr
    });
    match result {
        Ok(ptr) => ptr,
        Err(_) => std::process::exit(1),
    }
}

fn is_live_box(rc: *mut i64) -> bool {
    let address = rc.addr();
    CORE.try_with(|thread| {
        thread
            .live_boxes
            .try_borrow()
            .is_ok_and(|boxes| boxes.contains(&address))
    })
    .unwrap_or(false)
}

fn retire_live_box(rc: *mut i64) -> bool {
    let address = rc.addr();
    CORE.try_with(|thread| {
        thread
            .live_boxes
            .try_borrow_mut()
            .is_ok_and(|mut boxes| boxes.remove(&address))
    })
    .unwrap_or(false)
}

/// Increments the reference count of a boxed native aggregate (`STRUCT OR Error`).
/// Returns `0` on success or `-1` after recording `INVALID_IR` (null, misaligned,
/// unregistered/freed/foreign pointer, or non-positive count) or
/// `RETAIN_OVERFLOW` (`i64::MAX`).
#[allow(unsafe_code)] // C ABI export; validates live box membership before reading header.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_boxed_retain(rc: *mut i64) -> i32 {
    catch_unwind(|| {
        if rc.is_null() || !rc.is_aligned() || !is_live_box(rc) {
            record_invalid_arc(bn_catalog::text(
                "memory",
                "arc.boxed_retain_invalid_pointer",
            ));
            return -1;
        }
        // SAFETY: `rc` is non-null, aligned for `i64`, and verified live in this
        // thread's `live_boxes` set (single-thread owned, not yet freed).
        let current = unsafe { rc.read() };
        if current <= 0 {
            record_invalid_arc(bn_catalog::fill(
                "memory",
                "arc.boxed_retain_nonpositive",
                &[("current", &current)],
            ));
            return -1;
        }
        let Some(next) = current.checked_add(1) else {
            record_failure(RuntimeFailure {
                code: bn_catalog::text("memory", "arc.retain_overflow_code"),
                facts: vec![(
                    "detail",
                    bn_catalog::text("memory", "arc.boxed_retain_count_overflow").to_owned(),
                )],
            });
            return -1;
        };
        // SAFETY: same live thread-local refcount header slot as read above.
        unsafe { rc.write(next) };
        0
    })
    .unwrap_or(-1)
}

/// Decrements the reference count of a boxed native aggregate (`STRUCT OR Error`).
/// Returns `1` when the count reaches `0` (retiring the box before the caller
/// destroys and frees it), `0` when references remain, or `-1` after recording
/// `INVALID_IR` for a null, misaligned, unregistered/freed/foreign pointer, or
/// non-positive count.
#[allow(unsafe_code)] // C ABI export; validates live box membership before reading header.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_boxed_release(rc: *mut i64) -> i32 {
    catch_unwind(|| {
        if rc.is_null() || !rc.is_aligned() || !is_live_box(rc) {
            record_invalid_arc(bn_catalog::text(
                "memory",
                "arc.boxed_release_invalid_pointer",
            ));
            return -1;
        }
        // SAFETY: `rc` is non-null, aligned for `i64`, and verified live in this
        // thread's `live_boxes` set (single-thread owned, not yet freed).
        let current = unsafe { rc.read() };
        if current <= 0 {
            record_invalid_arc(bn_catalog::fill(
                "memory",
                "arc.boxed_release_nonpositive",
                &[("current", &current)],
            ));
            return -1;
        }
        let next = current - 1;
        // SAFETY: same live thread-local refcount header slot as read above.
        unsafe { rc.write(next) };
        if next == 0 {
            let _ = retire_live_box(rc);
            1
        } else {
            0
        }
    })
    .unwrap_or(-1)
}

/// Ends the destruction `bn_rt_arc_release` started (it returned `1`):
/// `0`, or `-1` after recording the failure.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_finish_destroy(id: u64) -> i32 {
    catch_unwind(|| {
        let id = ObjectId::from_bits(id);
        let Some(result) = try_with_core(|core| core.finish_destroy(id)) else {
            report_core_unavailable();
            return -1;
        };
        match result {
            Ok(()) => 0,
            Err(error) => {
                report_arc_failure(error);
                -1
            }
        }
    })
    .unwrap_or(-1)
}

/// Drop guard that tears down a task's fresh ARC core and restores the outer
/// core on every exit path, including unwinds.
struct FreshCoreGuard {
    outer: Option<ArcCore>,
    outer_statics: Option<HashMap<u64, u64>>,
    outer_visits: Option<BTreeSet<u64>>,
    outer_boxes: Option<BTreeSet<usize>>,
}

impl Drop for FreshCoreGuard {
    fn drop(&mut self) {
        // Run library destructors while the task's own core is still installed
        // so any reentrant ARC calls inside a destructor target the task core,
        // never the outer core.
        loop {
            let drained =
                try_with_core(ArcCore::drain_live_library_objects_with_boxes).unwrap_or_default();
            if drained.is_empty() {
                break;
            }
            for (destructor, address, box_address) in drained {
                bn_abi::run_library_destructor(destructor, address);
                if box_address != 0 {
                    free_object(box_address);
                }
            }
        }
        let outer = self.outer.take();
        let outer_statics = self.outer_statics.take();
        let outer_visits = self.outer_visits.take();
        let outer_boxes = self.outer_boxes.take();
        let finished = CORE
            .try_with(|thread| {
                if let Some(statics) = outer_statics
                    && let Ok(mut slot) = thread.static_refs.try_borrow_mut()
                {
                    *slot = statics;
                }
                if let Some(visits) = outer_visits
                    && let Ok(mut slot) = thread.accounted_visits.try_borrow_mut()
                {
                    *slot = visits;
                }
                let finished_boxes = outer_boxes
                    .and_then(|boxes| {
                        thread
                            .live_boxes
                            .try_borrow_mut()
                            .ok()
                            .map(|mut slot| std::mem::replace(&mut *slot, boxes))
                    })
                    .unwrap_or_default();
                let finished_core = outer.and_then(|outer_core| {
                    thread
                        .core
                        .try_borrow_mut()
                        .ok()
                        .map(|mut slot| std::mem::replace(&mut *slot, outer_core))
                });
                (finished_core, finished_boxes)
            })
            .ok();
        if let Some((finished_core, finished_boxes)) = finished {
            if let Some(finished_core) = finished_core {
                for address in finished_core.live_addresses() {
                    free_object(address);
                }
            }
            for address in finished_boxes {
                if let Ok(address) = u64::try_from(address) {
                    free_object(address);
                }
            }
        }
    }
}

/// Runs `task`, an `ASYNC` task's trampoline call, on a fresh core: its
/// module copy's objects. When it returns (or unwinds), the end of the task is
/// the end of that program (`0.7.md`, "Isolation and conformance"): what the
/// copy still holds — through its `STATIC` fields or a cycle — ceases to exist
/// with no `DESTRUCTOR`, and its memory is freed, as `bni` drops the copy's
/// core. The worker's own core comes back afterwards.
pub fn run_in_fresh_core<R>(task: impl FnOnce() -> R) -> R {
    let (outer, outer_statics, outer_visits, outer_boxes) = CORE.with(|thread| {
        (
            thread.core.replace(new_core()),
            thread.static_refs.replace(HashMap::new()),
            thread.accounted_visits.replace(BTreeSet::new()),
            thread.live_boxes.replace(BTreeSet::new()),
        )
    });
    let _guard = FreshCoreGuard {
        outer: Some(outer),
        outer_statics: Some(outer_statics),
        outer_visits: Some(outer_visits),
        outer_boxes: Some(outer_boxes),
    };
    task()
}

struct TaskCopyToken {
    copy_prev: *mut c_void,
    core_guard: FreshCoreGuard,
    output: crate::console::TaskOutputScope,
}

/// Saves the current thread's module copy and ARC core and installs fresh ones
/// for an isolated `ASYNC` / library-dispatched task trampoline, and starts
/// holding what the task writes (0.7.md, "Isolation and conformance").
///
/// Must be paired with [`bn_rt_task_copy_leave`] on the same thread.
#[allow(unsafe_code)] // C ABI: allocates an opaque state token for the trampoline.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_copy_enter() -> *mut c_void {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: paired with `bn_copy_abi_leave` inside `bn_rt_task_copy_leave`.
        let copy_prev = unsafe { bn_copy_abi::bn_copy_abi_enter() };
        let (outer, outer_statics, outer_visits, outer_boxes) = CORE.with(|thread| {
            (
                thread.core.replace(new_core()),
                thread.static_refs.replace(HashMap::new()),
                thread.accounted_visits.replace(BTreeSet::new()),
                thread.live_boxes.replace(BTreeSet::new()),
            )
        });
        let core_guard = FreshCoreGuard {
            outer: Some(outer),
            outer_statics: Some(outer_statics),
            outer_visits: Some(outer_visits),
            outer_boxes: Some(outer_boxes),
        };
        Box::into_raw(Box::new(TaskCopyToken {
            copy_prev,
            core_guard,
            output: crate::console::TaskOutputScope::enter(),
        }))
        .cast::<c_void>()
    }));
    result.unwrap_or(std::ptr::null_mut())
}

/// Restores the thread's module copy and ARC core saved by
/// [`bn_rt_task_copy_enter`], dropping the finished task's copy tables and ARC
/// core.
#[allow(unsafe_code)] // C ABI: reclaims the validated opaque token from `bn_rt_task_copy_enter`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_copy_leave(token: *mut c_void) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if token.is_null() || !token.cast::<TaskCopyToken>().is_aligned() {
            return;
        }
        // SAFETY: `token` was allocated by `bn_rt_task_copy_enter` on this thread.
        let boxed = unsafe { Box::from_raw(token.cast::<TaskCopyToken>()) };
        drop(boxed.core_guard);
        // SAFETY: `copy_prev` came from `bn_copy_abi_enter` on this thread.
        unsafe { bn_copy_abi::bn_copy_abi_leave(boxed.copy_prev) };
        drop(boxed.output);
    }));
}

/// Frees the memory of an object of a finished copy.
#[allow(unsafe_code)] // Releases a C allocation; no safe API frees it.
fn free_object(address: u64) {
    // Registered from a `usize` (`bn_rt_arc_register`), so it always fits.
    let Ok(address) = usize::try_from(address) else {
        return;
    };
    let object = std::ptr::with_exposed_provenance_mut::<c_void>(address);
    // SAFETY: `address` is what emitted code registered for an object it
    // allocated with the C allocator (`calloc`), the pointer its destruction
    // passes to `free`. Its core was taken off the thread before this call
    // and is dropped after it, so no release or weak read reaches the object
    // again, and the task whose copy held it has returned, so no live
    // reference remains (an `ASYNC` task shares no object with other code).
    unsafe { libc::free(object) };
}

fn info_line(info: &ObjectInfo) -> String {
    format!("{}{} strong={}", info.class, info.id, info.strong)
}

// The two debugger aids hold no closure: Rust files a closure in a
// namespace named after its function, and `lldb` then finds two
// `bn_rt_arc_dump` (the namespace and the function) and refuses
// `expr bn_rt_arc_dump()` as ambiguous. Their closures live in these.

fn live_objects() -> Vec<ObjectInfo> {
    try_with_core(|core| core.snapshot()).unwrap_or_default()
}

fn object_line(id: ObjectId) -> String {
    try_with_core(|core| core.info(id)).flatten().map_or_else(
        || format!("arc: {id} is not alive"),
        |info| format!("arc: {}", info_line(&info)),
    )
}

/// Debugger aid: prints every live object of this thread's copy to
/// `stderr`.
#[allow(unsafe_code)] // C ABI export for debuggers.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_dump() {
    let _ = catch_unwind(|| {
        let snapshot = live_objects();
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "arc: {} live object(s)", snapshot.len());
        for info in &snapshot {
            let _ = writeln!(stderr, "  {}", info_line(info));
        }
    });
}

/// Debugger aid: prints the object `id` names, or that it is not alive.
#[allow(unsafe_code)] // C ABI export for debuggers.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_arc_info(id: u64) {
    let _ = catch_unwind(|| {
        let line = object_line(ObjectId::from_bits(id));
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    });
}

/// Checks whether `id` names a currently live object or region in this thread's ARC core.
#[must_use]
pub fn is_object_alive(id: u64) -> bool {
    if id == 0 {
        return false;
    }
    try_with_core(|core| core.alive(ObjectId::from_bits(id))).unwrap_or(false)
}

/// Reports a `USE_AFTER_RELEASE` failure and terminates the process when a native
/// wrapper attempts to access a region whose last strong reference was released.
#[expect(
    clippy::exit,
    reason = "a runtime trap ends the program: the language's defined outcome of this failure"
)]
pub fn abort_use_after_release() -> ! {
    crate::trap_abi::mark_trapped();
    record_failure(RuntimeFailure {
        code: "USE_AFTER_RELEASE",
        facts: vec![(
            "detail",
            "allocation handle refers to released memory".to_string(),
        )],
    });
    crate::trap_abi::bn_rt_trap_report_failure(std::ptr::null());
    std::process::exit(1);
}

#[cfg(test)]
#[path = "arc_abi_tests.rs"]
mod tests;
