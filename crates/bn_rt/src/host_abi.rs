// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The context a compiled program passes into a library call.
//!
//! The host is process stdout, the live runtime policy and the runtime clock.
//! `allows` answers only for the two capabilities a descriptor may name.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use bn_abi::callback::BnCallbackValue;
use bn_abi::{
    ABI_LAYOUT_METRICS, BN_LAYOUT_MISMATCH, BN_NULL_ARGUMENT, BN_OK, BnLibraryDestructor,
    MAX_LAYOUT_METRICS, bn_ctx, bn_host_v1, bn_report, copy_terminated, first_layout_mismatch,
};

use crate::host_table_abi::{ARC_FAILED, ArcRelease, HostFiles, HostServices};
use crate::secure_fs::OpenMode;
use crate::task_abi::TaskShares;

/// The services of a compiled program's host: process stdout, the live
/// runtime policy, one file table for the process and the thread's ARC core.
/// `owner` is the archive of the calling library, which the compiled call names in its
/// context's `host_context`; empty outside a library call.
struct ProgramHost {
    owner: &'static [u8],
}

/// The program's open host files: they live until `file_close`.
fn program_files() -> std::sync::MutexGuard<'static, HostFiles> {
    static OPEN: LazyLock<Mutex<HostFiles>> = LazyLock::new(|| Mutex::new(HostFiles::new()));
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HostServices for ProgramHost {
    #[allow(unsafe_code, reason = "implements the HostServices contract")]
    unsafe fn with_context<T>(_host: *mut c_void, body: impl FnOnce(&mut Self) -> T) -> T {
        body(&mut Self {
            owner: CALLING_LIBRARY.get(),
        })
    }

    fn allows(&self, capability: u64) -> bool {
        crate::policy::allows(capability)
    }

    fn allows_filesystem(&self) -> bool {
        crate::policy::allows_filesystem()
    }

    fn console_write(&mut self, bytes: &[u8]) -> io::Result<()> {
        crate::console::libc_write_stdout(bytes)
    }

    fn console_flush(&mut self) -> io::Result<()> {
        crate::libc_fflush()
    }

    fn open_path(&self, path: &Path, mode: OpenMode) -> io::Result<File> {
        crate::policy::open_path(path, mode)
    }

    fn create_staged_path(
        &self,
        path: &Path,
        replace: bool,
    ) -> io::Result<(File, crate::secure_fs::PrivateOutput)> {
        crate::policy::current().fs().stage_output(path, replace)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        crate::policy::current().fs().create_dir_all(path)
    }

    fn publish_private_path(
        &self,
        path: &Path,
        file: File,
        output: crate::secure_fs::PrivateOutput,
    ) -> io::Result<()> {
        crate::policy::current()
            .fs()
            .publish_private_output(path, file, output)
    }

    fn authorize_path(&self, path: &Path, write: bool) -> io::Result<()> {
        use bn_core_fs::FsEntryPolicy as _;
        crate::policy::current().fs().authorize(path, write)
    }

    fn ffi_path(&self, index: usize) -> Option<std::path::PathBuf> {
        crate::policy::current().ffi_path(index).map(Path::to_owned)
    }

    fn program_directory(&self) -> Option<std::path::PathBuf> {
        executable_directory()
    }

    fn with_files<T>(&mut self, body: impl FnOnce(&mut HostFiles, &[u8]) -> T) -> T {
        body(&mut program_files(), self.owner)
    }

    fn timestamp_ms(&mut self) -> i64 {
        crate::timestamp_ms()
    }

    fn arc_register(
        &mut self,
        class: String,
        address: u64,
        destructor: Option<BnLibraryDestructor>,
    ) -> u64 {
        crate::arc_abi::register_library(class, address, destructor)
    }

    fn arc_resolve(&mut self, handle: u64, class: &str) -> Option<u64> {
        crate::arc_abi::resolve_library(handle, class)
    }

    fn arc_retain(&mut self, handle: u64) -> i32 {
        crate::arc_abi::bn_rt_arc_retain(handle, 0, 0)
    }

    fn arc_release(&mut self, handle: u64) -> ArcRelease {
        // The runtime entry runs a library destructor outside its core and
        // frees the object box itself.
        ArcRelease::Done(crate::arc_abi::bn_rt_arc_release(handle, 0, 0))
    }

    fn arc_destroyed(&mut self, _handle: u64) -> i32 {
        // `arc_release` never asks the table to destroy.
        ARC_FAILED
    }
}

thread_local! {
    /// The archive of the library this thread's last library context was made
    /// for: the owner of the files that library opens and uses.
    static CALLING_LIBRARY: std::cell::Cell<&'static [u8]> = const { std::cell::Cell::new(&[]) };
}

/// Names the library the context just made by [`bn_abi_program_context_init`]
/// is for: `owner` is the address of the private NUL-terminated archive name
/// the compiled program holds, or null for a runtime call. BN code a library
/// call runs is a callback, which sets the name aside ([`CallerLibrary`]), so
/// the name stays right for the call.
#[allow(
    unsafe_code,
    reason = "reads the archive name constant of the compiled program image"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_program_context_owner(owner: *const std::ffi::c_char) {
    crate::ffi_boundary_abi::guarded((), || {
        let name: &'static [u8] = if owner.is_null() {
            &[]
        } else {
            // SAFETY: the compiled program passes the address of one of its
            // private NUL-terminated constants, alive for the whole program.
            unsafe { std::ffi::CStr::from_ptr(owner) }.to_bytes()
        };
        CALLING_LIBRARY.set(name);
    });
}

static PROGRAM_HOST: bn_host_v1 = crate::host_table_abi::table::<ProgramHost>();

struct ProgramSlot {
    report: bn_report,
    ctx: bn_ctx,
}

fn program_slot() -> ProgramSlot {
    ProgramSlot {
        report: bn_report::empty(),
        ctx: bn_ctx::new(
            &raw const PROGRAM_HOST,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ),
    }
}

thread_local! {
    static PROGRAM: RefCell<ProgramSlot> = RefCell::new(program_slot());
}

/// Initializes a caller-owned `bn_ctx` and `bn_report` for a single native
/// call, keeping nested/reentrant callbacks isolated on their own stack frame.
#[allow(
    unsafe_code,
    reason = "initializes caller-allocated bn_ctx and bn_report slots"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_program_context_init(ctx: *mut bn_ctx, report: *mut bn_report) {
    crate::ffi_boundary_abi::guarded((), || {
        if ctx.is_null() || !ctx.is_aligned() || report.is_null() || !report.is_aligned() {
            return;
        }
        crate::error_abi::clear_error_report();
        // SAFETY: `report` was checked non-null and aligned, and is owned by the caller's frame.
        unsafe { report.write(bn_report::empty()) };
        // SAFETY: `ctx` was checked non-null and aligned, and is owned by the caller's frame.
        unsafe {
            ctx.write(
                bn_ctx::new(&raw const PROGRAM_HOST, std::ptr::null_mut(), report)
                    .of_copy(bn_copy_abi::bn_copy_abi_id()),
            );
        }
    });
}

/// The context a compiled program passes into a library call.
#[allow(
    unsafe_code,
    reason = "the returned pointer addresses this thread's slot"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_program_context() -> *const bn_ctx {
    crate::ffi_boundary_abi::guarded(std::ptr::null(), || {
        PROGRAM.with(|slot| {
            let slot = &mut *slot.borrow_mut();
            slot.ctx.host = &raw const PROGRAM_HOST;
            slot.ctx.report = &raw mut slot.report;
            slot.ctx = slot.ctx.of_copy(bn_copy_abi::bn_copy_abi_id());
            &raw const slot.ctx
        })
    })
}

/// Installs or narrows the artifact ceiling and applies the environment
/// inputs (`policy::install_artifact_policy`), then makes this thread's program context, so
/// the slot exists before user code (`allows` still reads the live policy).
/// A malformed input is reported on stderr and returns `POLICY_INVALID`;
/// emitted `Start` then calls `bn_rt_policy_check`, which stops the process.
/// It is the first call of the program, so it also prepares the output.
#[allow(unsafe_code, reason = "C ABI export called by emitted Start")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_init(version: u32, ceiling: u64) -> i32 {
    crate::ffi_boundary_abi::guarded(crate::policy::POLICY_INVALID, || {
        crate::terminal::prepare_output();
        let status = crate::policy::install_artifact_policy(version, ceiling);
        if status == crate::policy::POLICY_OK {
            let _ = bn_abi_program_context();
        }
        status
    })
}

struct OwnedReport {
    operation: CString,
    message: CString,
    cause: CString,
}

fn report_texts() -> std::sync::MutexGuard<'static, HashMap<usize, OwnedReport>> {
    static REPORT_TEXTS: LazyLock<Mutex<HashMap<usize, OwnedReport>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    REPORT_TEXTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn report_key(report: *mut bn_report) -> usize {
    report.addr()
}

/// Writes `owned` into `report`. The buffers stay valid after `owned` is moved
/// into the table.
#[allow(
    unsafe_code,
    reason = "stores the copied pointers into the host report"
)]
fn store_report(report: *mut bn_report, code: i32, owned: &OwnedReport) {
    // SAFETY: `bn_report_set` checked that `report` is non-null and aligned.
    let slot = unsafe { &mut *report };
    slot.code = code;
    slot.operation = owned.operation.as_ptr().cast_mut();
    slot.message = owned.message.as_ptr().cast_mut();
    slot.cause = owned.cause.as_ptr().cast_mut();
    slot.domain = std::ptr::null_mut();
}

/// Records `code` and the three texts on the report `ctx` points at.
/// A null or misaligned context or report writes nothing. A text without a
/// terminator inside the bound writes nothing.
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI: the host passes the context and the report strings"
)]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn bn_report_set(
    ctx: *const bn_ctx,
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) -> i32 {
    crate::ffi_boundary_abi::guarded(bn_abi::HOST_ERR_OTHER, || {
        if ctx.is_null() || !ctx.is_aligned() {
            return BN_NULL_ARGUMENT;
        }
        // SAFETY: `ctx` is non-null, aligned, and kept alive by the host for this call.
        let report = unsafe { (*ctx).report };
        if report.is_null() || !report.is_aligned() {
            return BN_NULL_ARGUMENT;
        }
        // SAFETY: `operation`, `message`, and `cause` are null or bounded C strings.
        let operation = match unsafe { copy_terminated(operation) } {
            Ok(text) => text,
            Err(status) => return status,
        };
        // SAFETY: `message` is null or a bounded C string.
        let message = match unsafe { copy_terminated(message) } {
            Ok(text) => text,
            Err(status) => return status,
        };
        // SAFETY: `cause` is null or a bounded C string.
        let cause = match unsafe { copy_terminated(cause) } {
            Ok(text) => text,
            Err(status) => return status,
        };
        let owned = OwnedReport {
            operation,
            message,
            cause,
        };
        // Pointers are taken before the move. Moving a `CString` keeps its buffer.
        store_report(report, code, &owned);
        drop(report_texts().insert(report_key(report), owned));
        BN_OK
    })
}

/// Drops the texts of `report` and leaves it empty. A null pointer and a
/// second call are no-ops.
///
/// # Safety
///
/// If `report` is non-null, it must be valid for writes and properly aligned.
#[allow(unsafe_code, reason = "the host passes the report it owns")]
pub unsafe fn bn_report_clear(report: *mut bn_report) {
    if report.is_null() || !report.is_aligned() {
        return;
    }
    // SAFETY: `report` is non-null and aligned. The caller guarantees it is valid for writes.
    let slot = unsafe { &mut *report };
    *slot = bn_report::empty();
    drop(report_texts().remove(&report_key(report)));
}

fn record_host_failure(ctx: *const bn_ctx, code: i32, operation: &str, message: &str) -> i32 {
    let to_cstr = |value: &str| {
        let cut = value.split('\0').next().unwrap_or_default();
        CString::new(cut).unwrap_or_default()
    };
    let (operation, message, cause) = (to_cstr(operation), to_cstr(message), CString::default());
    let _recorded = bn_report_set(
        ctx,
        code,
        operation.as_ptr(),
        message.as_ptr(),
        cause.as_ptr(),
    );
    code
}

/// Compares the C compiler's layout measurements (`sizeof`, `alignof` and
/// every field `offsetof` of `bn_report`, `bn_host_v1` and `bn_ctx`) against
/// Rust's layout. On mismatch, records the differing field name on the report
/// of `ctx` and returns [`BN_LAYOUT_MISMATCH`].
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI: the C probe passes its layout array to compare with Rust"
)]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_verify_layout(
    ctx: *const bn_ctx,
    c_values: *const u32,
    count: u32,
) -> i32 {
    crate::ffi_boundary_abi::guarded(bn_abi::HOST_ERR_OTHER, || {
        if c_values.is_null() || !c_values.is_aligned() {
            return BN_NULL_ARGUMENT;
        }
        let bounded = usize::try_from(count)
            .unwrap_or(MAX_LAYOUT_METRICS)
            .min(MAX_LAYOUT_METRICS);
        // SAFETY: `c_values` is non-null, aligned, and the C caller supplies `count` `u32` slots.
        let slice = unsafe { std::slice::from_raw_parts(c_values, bounded) };
        if let Some(mismatch) = first_layout_mismatch(slice) {
            return record_host_failure(ctx, BN_LAYOUT_MISMATCH, "bn_abi_verify_layout", &mismatch);
        }
        if usize::try_from(count).unwrap_or(usize::MAX) != ABI_LAYOUT_METRICS.len() {
            let rust_len = ABI_LAYOUT_METRICS.len();
            let mismatch = format!("bn_abi.layout_count:{count}!={rust_len}");
            return record_host_failure(ctx, BN_LAYOUT_MISMATCH, "bn_abi_verify_layout", &mismatch);
        }
        BN_OK
    })
}

/// Copies this call's report into the thread-local the compiled `Error` reads,
/// then clears the report so its code is reset and its strings are freed.
/// A null context, a null report, or an empty report (`code == 0` with no
/// texts) leaves that local alone.
#[allow(
    unsafe_code,
    reason = "reads and clears the report pointer of the context the caller passed"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_adopt_report(ctx: *const bn_ctx) {
    crate::ffi_boundary_abi::guarded((), || {
        if ctx.is_null() || !ctx.is_aligned() {
            return;
        }
        let report = report_ptr(ctx);
        if report.is_null() || !report.is_aligned() {
            return;
        }
        let code = report_code(report);
        let operation_ptr = field_operation(report);
        let message_ptr = field_message(report);
        let cause_ptr = field_cause(report);
        let domain = report_text(field_domain(report));
        if code == BN_OK && operation_ptr.is_null() && message_ptr.is_null() && cause_ptr.is_null()
        {
            // SAFETY: `report` is non-null, aligned, and owned by the caller's frame.
            unsafe { bn_report_clear(report) };
            return;
        }
        let operation = report_text(operation_ptr);
        let message = report_text(message_ptr);
        let cause = report_text(cause_ptr);
        if code != BN_OK || !operation.is_empty() || !message.is_empty() || !cause.is_empty() {
            crate::error_abi::set_forwarded_report(&domain, code, &operation, message, cause);
        }
        // SAFETY: `report` is non-null, aligned, and owned by the caller's frame.
        unsafe { bn_report_clear(report) };
    });
}

#[allow(unsafe_code, reason = "reads the report pointer of a non-null context")]
fn report_ptr(ctx: *const bn_ctx) -> *mut bn_report {
    // SAFETY: the caller checked that `ctx` is non-null.
    unsafe { (*ctx).report }
}

#[allow(unsafe_code, reason = "reads the code of a non-null report")]
fn report_code(report: *mut bn_report) -> i32 {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).code }
}

#[allow(unsafe_code, reason = "reads one string pointer of a non-null report")]
fn field_operation(report: *mut bn_report) -> *const c_char {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).operation }
}

#[allow(unsafe_code, reason = "reads one string pointer of a non-null report")]
fn field_message(report: *mut bn_report) -> *const c_char {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).message }
}

#[allow(unsafe_code, reason = "reads one string pointer of a non-null report")]
fn field_cause(report: *mut bn_report) -> *const c_char {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).cause }
}

#[allow(unsafe_code, reason = "reads one string pointer of a non-null report")]
fn field_domain(report: *mut bn_report) -> *const c_char {
    // SAFETY: the caller checked that `report` is non-null.
    unsafe { (*report).domain }
}

/// The report text, or empty when the pointer is null, unterminated, or not UTF-8.
#[allow(
    unsafe_code,
    reason = "reads bounded report text written by bn_report_set"
)]
fn report_text(text: *const c_char) -> String {
    // SAFETY: `text` is null or a NUL-terminated string owned by `bn_abi::report`.
    unsafe { bn_abi::bounded_text(text) }.unwrap_or_default()
}

/// The exit status of a refused native provider load, before `Start` runs.
const LOAD_REFUSED_EXIT: i32 = 2;

/// Loads one dynamically-bound native provider at executable startup before
/// `Start` executes, resolving all required symbols and populating every
/// non-null function-pointer slot. Refusal prints `LIBRARY_LOAD_REFUSED` and
/// exits with status 2 before any user code runs.
#[allow(
    unsafe_code,
    reason = "C ABI startup loader reads static metadata tables and populates function-pointer slots"
)]
#[expect(
    clippy::exit,
    reason = "a refused native provider stops the compiled executable before Start with exit 2"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_native_load_provider(
    archive: *const c_char,
    expected_abi: u32,
    expected_hash: *const u8,
    symbol_names: *const *const c_char,
    symbol_slots: *const *mut *const c_void,
    symbol_count: u64,
) {
    // A panic while loading is a refusal: no user code runs with unfilled slots.
    let loaded = crate::ffi_boundary_abi::guarded(false, || {
        const MAX_PROVIDER_SYMBOLS: usize = 4096;
        if archive.is_null() || expected_hash.is_null() {
            std::process::exit(LOAD_REFUSED_EXIT);
        }
        // SAFETY: `archive` is a bounded NUL-terminated C string emitted by `bnc`.
        let Some(archive_str) = (unsafe { bn_abi::bounded_text(archive) }) else {
            std::process::exit(LOAD_REFUSED_EXIT);
        };
        let mut hash = [0u8; 32];
        // SAFETY: `expected_hash` points to a static 32-byte array emitted by `bnc`.
        let hash_slice = unsafe { std::slice::from_raw_parts(expected_hash, 32) };
        hash.copy_from_slice(hash_slice);

        let Ok(count) = usize::try_from(symbol_count) else {
            std::process::exit(LOAD_REFUSED_EXIT);
        };
        if count > MAX_PROVIDER_SYMBOLS {
            std::process::exit(LOAD_REFUSED_EXIT);
        }
        if count > 0
            && (symbol_names.is_null()
                || symbol_slots.is_null()
                || !symbol_names.is_aligned()
                || !symbol_slots.is_aligned())
        {
            std::process::exit(LOAD_REFUSED_EXIT);
        }
        let name_ptrs: &[*const c_char] = if count == 0 {
            &[]
        } else {
            // SAFETY: `symbol_names` is an aligned static array of `count <= MAX_PROVIDER_SYMBOLS` C string pointers emitted by `bnc`.
            unsafe { std::slice::from_raw_parts(symbol_names, count) }
        };
        let slot_ptrs: &[*mut *const c_void] = if count == 0 {
            &[]
        } else {
            // SAFETY: `symbol_slots` is an aligned static array of `count <= MAX_PROVIDER_SYMBOLS` slot pointers emitted by `bnc`.
            unsafe { std::slice::from_raw_parts(symbol_slots, count) }
        };

        let mut owned_names: Vec<String> = Vec::with_capacity(count);
        for &ptr in name_ptrs {
            if ptr.is_null() {
                std::process::exit(LOAD_REFUSED_EXIT);
            }
            // SAFETY: each entry of `symbol_names` is a bounded NUL-terminated C string emitted by `bnc`.
            let Some(name) = (unsafe { bn_abi::bounded_text(ptr) }) else {
                std::process::exit(LOAD_REFUSED_EXIT);
            };
            owned_names.push(name);
        }
        let names: Vec<&str> = owned_names.iter().map(String::as_str).collect();

        let request = bn_native_loader::ProviderRequest {
            archive: &archive_str,
            expected_abi,
            expected_hash: hash,
            required_symbols: &names,
        };
        let native_home = bn_native_loader::bnc_native_home();
        let policy = crate::policy::live();
        let loaded = match bn_native_loader::load_provider(
            native_home.as_deref(),
            policy.native_roots(),
            &request,
        ) {
            Ok(loaded) => loaded,
            Err(refusal) => {
                crate::trap_abi::write_report(&bn_native_loader::format_diagnostic(&refusal));
                std::process::exit(LOAD_REFUSED_EXIT);
            }
        };

        for (name, &slot) in names.iter().zip(slot_ptrs.iter()) {
            if slot.is_null() || !slot.is_aligned() {
                continue;
            }
            let Some(sym) = loaded.symbol(name) else {
                std::process::exit(LOAD_REFUSED_EXIT);
            };
            // SAFETY: `slot` is an aligned emitted internal `ptr` global in this executable, written before `Start`.
            unsafe { slot.write(sym.as_ptr()) };
        }
        true
    });
    if !loaded {
        std::process::exit(LOAD_REFUSED_EXIT);
    }
}

// ---- The program copy a library callback runs in (0.7.md, "Isolation and
// conformance"). Unlike a task, a callback may run on the thread of the program
// that called the library: that program's `STATIC` fields are set aside while it
// runs and are back when it returns. What the callback writes goes to its
// caller's output, for nothing awaits it.

/// The unit of the block that keeps the caller's `STATIC` fields: its
/// alignment is at least that of any of them.
type StaticsUnit = u128;

/// The library whose call the callback runs in, back when the copy ends: the
/// callback may call other libraries on this thread.
struct CallerLibrary(&'static [u8]);

impl CallerLibrary {
    fn set_aside() -> Self {
        Self(CALLING_LIBRARY.replace(&[]))
    }
}

impl Drop for CallerLibrary {
    fn drop(&mut self) {
        CALLING_LIBRARY.set(self.0);
    }
}

struct CallbackCopy {
    library: CallerLibrary,
    copy: crate::arc_abi::ModuleCopy,
    /// The library objects the caller passed, held while the callback runs.
    shares: Option<TaskShares>,
    /// The caller's `STATIC` fields, which the emitted code writes and reads.
    statics: Vec<StaticsUnit>,
}

/// A block of at least `bytes` bytes.
fn statics_block(bytes: usize) -> Vec<StaticsUnit> {
    vec![StaticsUnit::default(); bytes.div_ceil(size_of::<StaticsUnit>())]
}

/// Begins the copy of a callback that takes the `count` cells at `arguments`,
/// with room for `statics_bytes` of its caller's `STATIC` fields. The token,
/// or null when the copy could not begin or the callback is left out
/// ([`crate::trap_abi::refuses_callbacks`]); [`bn_rt_callback_copy_leave`] ends
/// it on the same thread.
#[allow(
    unsafe_code,
    reason = "C ABI export returning an opaque token to the trampoline"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_callback_copy_enter(
    arguments: *const BnCallbackValue,
    count: u32,
    statics_bytes: u64,
) -> *mut c_void {
    crate::ffi_boundary_abi::guarded(std::ptr::null_mut(), || {
        if crate::trap_abi::refuses_callbacks() {
            return std::ptr::null_mut();
        }
        let Ok(bytes) = usize::try_from(statics_bytes) else {
            return std::ptr::null_mut();
        };
        // Read in the caller's core, before the copy has its own.
        let shares = TaskShares::of(arguments, count);
        let statics = statics_block(bytes);
        Box::into_raw(Box::new(CallbackCopy {
            library: CallerLibrary::set_aside(),
            copy: crate::arc_abi::ModuleCopy::enter(),
            shares,
            statics,
        }))
        .cast()
    })
}

/// The block of the token that keeps the caller's `STATIC` fields.
#[allow(
    unsafe_code,
    reason = "C ABI export reading the trampoline's opaque token"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_callback_copy_statics(token: *mut c_void) -> *mut c_void {
    crate::ffi_boundary_abi::guarded(std::ptr::null_mut(), || {
        let token = token.cast::<CallbackCopy>();
        if token.is_null() || !token.is_aligned() {
            return std::ptr::null_mut();
        }
        // SAFETY: `token` came from `bn_rt_callback_copy_enter` and has not ended;
        // only its trampoline, on this thread, uses it.
        unsafe { (*token).statics.as_mut_ptr().cast() }
    })
}

/// The library object of argument `index` in the callback's own ARC core: its
/// id there. `id`, the caller's, stays as it is when it names no object of the
/// caller's core: a library may pass a handle only it can read.
#[allow(
    unsafe_code,
    reason = "C ABI export reading the trampoline's opaque token"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_callback_adopt(token: *const c_void, index: u32, id: u64) -> u64 {
    crate::ffi_boundary_abi::guarded(0, || {
        let token = token.cast::<CallbackCopy>();
        if token.is_null() || !token.is_aligned() {
            return 0;
        }
        // SAFETY: `token` came from `bn_rt_callback_copy_enter` and has not
        // ended; only its trampoline, on this thread, uses it.
        let shares = unsafe { &(*token).shares };
        shares
            .as_ref()
            .and_then(|shares| shares.adopt(index))
            .unwrap_or(id)
    })
}

/// Ends the copy [`bn_rt_callback_copy_enter`] began: what the callback still
/// holds ceases to exist, and the caller's own objects are current again.
#[allow(
    unsafe_code,
    reason = "C ABI export reclaiming the trampoline's opaque token"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_callback_copy_leave(token: *mut c_void) {
    let token = token.cast::<CallbackCopy>();
    if token.is_null() || !token.is_aligned() {
        return;
    }
    crate::ffi_boundary_abi::guarded((), || {
        let CallbackCopy {
            library,
            copy,
            shares,
            ..
        } =
            // SAFETY: `token` came from `bn_rt_callback_copy_enter` on this
            // thread, and its trampoline ends it once.
            *unsafe { Box::from_raw(token) };
        drop(copy);
        // Last: this may be the last holder, whose destructor runs in the
        // caller's copy.
        drop(shares);
        drop(library);
    });
}

/// Releases what a finished copy still holds, before its memory is reclaimed:
/// `statics` releases the values of its `STATIC` fields and `fields` those of
/// one object. Every live object has one more owner meanwhile, so none is
/// destroyed and no `DESTRUCTOR` runs, not even when objects hold each other.
/// A library object has no such owner: its destructor calls no function back.
#[allow(
    unsafe_code,
    reason = "C ABI export for the trampolines, and reads the objects' addresses"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_copy_release(
    statics: Option<extern "C" fn()>,
    fields: Option<extern "C" fn(*mut c_void)>,
) {
    crate::ffi_boundary_abi::guarded((), || {
        crate::trap_abi::taking_down(|| release_held(statics, fields));
    });
}

fn release_held(statics: Option<extern "C" fn()>, fields: Option<extern "C" fn(*mut c_void)>) {
    let held = crate::arc_abi::hold_live_objects();
    if let Some(statics) = statics {
        statics();
    }
    let Some(fields) = fields else {
        return;
    };
    for address in held {
        // Registered from a `usize` (`bn_rt_arc_register`), so it always fits.
        if let Ok(address) = usize::try_from(address) {
            fields(std::ptr::with_exposed_provenance_mut(address));
        }
    }
}

#[cfg(test)]
#[path = "host_abi_callback_tests.rs"]
mod callback_tests;

#[cfg(test)]
#[path = "host_abi_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "host_abi_library_tests.rs"]
mod library_tests;

/// The directory of the running executable, the program when it is compiled.
pub(crate) fn executable_directory() -> Option<std::path::PathBuf> {
    let executable = std::env::current_exe().ok()?;
    // Linux gives the real path; the first argument may have the name the user wrote.
    let started = std::env::args_os().next().map(std::path::PathBuf::from);
    let started = started.filter(
        |name| match (name.canonicalize(), executable.canonicalize()) {
            (Ok(name), Ok(executable)) => name == executable,
            _ => false,
        },
    );
    program_directory(&started.unwrap_or(executable))
}

/// The directory of `program`, as the user wrote it when that names the same
/// place: a path the user writes the same way is then inside it, where the
/// system has another name for it (`/private/var` for `/var`, `\\?\C:` for `C:`).
pub(crate) fn program_directory(program: &Path) -> Option<std::path::PathBuf> {
    let real = program.canonicalize().ok()?;
    let real = real.parent()?;
    let written = std::path::absolute(program).ok()?;
    let written = written.parent()?;
    let same = written.canonicalize().is_ok_and(|folder| folder == real);
    Some(if same { written } else { real }.to_owned())
}
