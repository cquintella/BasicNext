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
use std::io::{self, Read as _, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use bn_abi::{
    ABI_LAYOUT_METRICS, BN_LAYOUT_MISMATCH, BN_NULL_ARGUMENT, BN_OK, BnLibraryDestructor,
    MAX_LAYOUT_METRICS, bn_ctx, bn_host_v1, bn_report, copy_terminated, first_layout_mismatch,
};

use crate::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM, allows};

/// A host callback refused the operation.
const HOST_REFUSED: i32 = 1;
/// Capability a descriptor names with `uses Console`.
const CAPABILITY_CONSOLE: &str = "Console";
/// Capability a descriptor names with `uses FileSystem`.
const CAPABILITY_FILESYSTEM: &str = "FileSystem";

struct OpenFiles {
    next: u64,
    /// Each file behind its own lock: a write holds that file only, never the
    /// table, so a slow write does not stall the other files.
    files: HashMap<u64, Arc<Mutex<File>>>,
}

fn open_files() -> std::sync::MutexGuard<'static, OpenFiles> {
    static OPEN: LazyLock<Mutex<OpenFiles>> = LazyLock::new(|| {
        Mutex::new(OpenFiles {
            next: 1,
            files: HashMap::new(),
        })
    });
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[allow(unsafe_code, reason = "runtime capability CStr")]
extern "C" fn program_allows(_host: *mut c_void, capability: *const c_char) -> i32 {
    // SAFETY: `capability` is a NUL-terminated C string from the library call.
    let Some(name) = (unsafe { bn_abi::bounded_text(capability) }) else {
        return HOST_REFUSED;
    };
    let granted = if name == CAPABILITY_CONSOLE {
        allows(POLICY_CONSOLE)
    } else if name == CAPABILITY_FILESYSTEM {
        crate::policy::allows_filesystem()
    } else {
        false
    };
    if granted { BN_OK } else { HOST_REFUSED }
}

#[allow(unsafe_code, reason = "runtime console slice")]
extern "C" fn program_console_write(_host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    if !allows(POLICY_CONSOLE) {
        return bn_abi::HOST_ERR_PERMISSION_DENIED;
    }
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    match crate::console::libc_write_stdout(slice) {
        Ok(()) => BN_OK,
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

extern "C" fn program_console_flush(_host: *mut c_void) -> i32 {
    if !allows(POLICY_CONSOLE) {
        return bn_abi::HOST_ERR_PERMISSION_DENIED;
    }
    match crate::libc_fflush() {
        Ok(()) => BN_OK,
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

/// Converts an ABI open mode constant into a [`crate::secure_fs::OpenMode`].
#[must_use]
pub const fn open_mode_from_abi(mode: i32) -> Option<crate::secure_fs::OpenMode> {
    match mode {
        bn_abi::BN_FILE_OPEN_READ => Some(crate::secure_fs::OpenMode::Read),
        bn_abi::BN_FILE_OPEN_WRITE => Some(crate::secure_fs::OpenMode::Write),
        bn_abi::BN_FILE_OPEN_APPEND => Some(crate::secure_fs::OpenMode::Append),
        _ => None,
    }
}

/// Reads up to `buffer.len()` bytes from `opened`, returning the count as `i64`.
///
/// # Errors
///
/// Propagates any underlying `io::Error` from `Read::read`.
pub fn read_host_file_into(opened: &mut File, buffer: &mut [u8]) -> io::Result<i64> {
    if buffer.is_empty() {
        return Ok(0);
    }
    let count = opened.read(buffer)?;
    i64::try_from(count).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

#[allow(unsafe_code, reason = "runtime file open path and handle out slot")]
extern "C" fn program_file_open_mode(
    _host: *mut c_void,
    path: *const c_char,
    mode: i32,
    file: *mut u64,
) -> i32 {
    if file.is_null() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    // SAFETY: `file` was checked non-null and is owned by the caller.
    unsafe { file.write(0) };
    let Some(open_mode) = open_mode_from_abi(mode) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let Some(text) = (unsafe { bn_abi::bounded_non_empty_text(path) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    if !allows(POLICY_FILESYSTEM) {
        return bn_abi::HOST_ERR_PERMISSION_DENIED;
    }
    let opened = match crate::policy::open_path(Path::new(&text), open_mode) {
        Ok(opened) => opened,
        Err(error) => return bn_abi::host_status_from_io_error(&error),
    };
    let mut files = open_files();
    let handle = files.next;
    files.next = files.next.saturating_add(1);
    drop(files.files.insert(handle, Arc::new(Mutex::new(opened))));
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
}

extern "C" fn program_file_open(host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    program_file_open_mode(host, path, bn_abi::BN_FILE_OPEN_APPEND, file)
}

#[allow(unsafe_code, reason = "runtime file read buffer and out_read slot")]
extern "C" fn program_file_read(
    _host: *mut c_void,
    file: u64,
    buffer: *mut u8,
    length: i64,
    out_read: *mut i64,
) -> i32 {
    if out_read.is_null() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    // SAFETY: `out_read` was checked non-null and is owned by the caller.
    unsafe { out_read.write(0) };
    // SAFETY: `buffer` is valid for writes of `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice_mut(buffer, length) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    let Some(opened) = open_files().files.get(&file).map(Arc::clone) else {
        return bn_abi::HOST_ERR_BROKEN_PIPE;
    };
    let mut opened = opened.lock().unwrap_or_else(PoisonError::into_inner);
    match read_host_file_into(&mut opened, slice) {
        Ok(count) => {
            // SAFETY: `out_read` was checked non-null and is owned by the caller.
            unsafe { out_read.write(count) };
            BN_OK
        }
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

#[allow(unsafe_code, reason = "runtime file slice")]
extern "C" fn program_file_write(
    _host: *mut c_void,
    file: u64,
    bytes: *const u8,
    length: i64,
) -> i32 {
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    let Some(opened) = open_files().files.get(&file).map(Arc::clone) else {
        return bn_abi::HOST_ERR_BROKEN_PIPE;
    };
    let mut opened = opened.lock().unwrap_or_else(PoisonError::into_inner);
    match opened.write_all(slice) {
        Ok(()) => BN_OK,
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

extern "C" fn program_file_close(_host: *mut c_void, file: u64) -> i32 {
    let mut files = open_files();
    if files.files.remove(&file).is_some() {
        BN_OK
    } else {
        HOST_REFUSED
    }
}

extern "C" fn program_timestamp(_host: *mut c_void) -> i64 {
    crate::timestamp_ms()
}

extern "C" fn program_invoke(
    _host: *mut c_void,
    _callback: u64,
    _arguments: *const u64,
    _count: i64,
) -> i32 {
    HOST_REFUSED
}

extern "C" fn program_arc_register(
    _host: *mut c_void,
    class: *const c_char,
    payload: *mut c_void,
    destructor: Option<BnLibraryDestructor>,
) -> u64 {
    crate::arc_abi::bn_rt_arc_register_library(class, payload, destructor)
}

extern "C" fn program_arc_resolve(
    _host: *mut c_void,
    handle: u64,
    class: *const c_char,
) -> *mut c_void {
    crate::arc_abi::bn_rt_arc_resolve_library(handle, class)
}

extern "C" fn program_arc_retain(_host: *mut c_void, handle: u64) -> i32 {
    crate::arc_abi::bn_rt_arc_retain(handle, 0, 0)
}

extern "C" fn program_arc_release(_host: *mut c_void, handle: u64) -> i32 {
    crate::arc_abi::bn_rt_arc_release(handle, 0, 0)
}

/// Host-table `string_bytes` implementation shared by `bnc` and `bni`.
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "reads a borrowed BN STRING header and writes byte view into caller-owned out slots"
)]
pub extern "C" fn host_string_bytes(
    _host: *mut c_void,
    text: *const c_char,
    out_bytes: *mut *const u8,
    out_len: *mut u64,
) -> i32 {
    if !out_bytes.is_null() {
        // SAFETY: `out_bytes` was checked non-null and is owned by the caller.
        unsafe { out_bytes.write(std::ptr::null()) };
    }
    if !out_len.is_null() {
        // SAFETY: `out_len` was checked non-null and is owned by the caller.
        unsafe { out_len.write(0) };
    }
    if out_bytes.is_null() || out_len.is_null() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    let Some(bytes) = crate::string::slice_from_raw(text) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    if std::str::from_utf8(bytes).is_err() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    let Ok(len) = u64::try_from(bytes.len()) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    // SAFETY: `out_bytes` was checked non-null and is owned by the caller.
    unsafe { out_bytes.write(bytes.as_ptr()) };
    // SAFETY: `out_len` was checked non-null and is owned by the caller.
    unsafe { out_len.write(len) };
    BN_OK
}

/// Host-table `string_new` implementation shared by `bnc` and `bni`.
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "validates bounded UTF-8 bytes and writes a host-owned STRING pointer into caller-owned slot"
)]
pub extern "C" fn host_string_new(
    _host: *mut c_void,
    bytes: *const u8,
    length: i64,
    out: *mut *mut c_char,
) -> i32 {
    if out.is_null() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    // SAFETY: `out` was checked non-null and is owned by the caller.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::string_slice(bytes, length) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    if std::str::from_utf8(slice).is_err() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    let allocated = crate::string::c_string_from_bytes(slice);
    if allocated.is_null() {
        return bn_abi::HOST_ERR_OTHER;
    }
    // SAFETY: `out` was checked non-null and is owned by the caller.
    unsafe { out.write(allocated) };
    BN_OK
}

/// Host-table `string_release` implementation shared by `bnc` and `bni`.
pub extern "C" fn host_string_release(_host: *mut c_void, text: *mut c_char) -> i32 {
    if !text.is_null() {
        let _ = crate::string::bn_rt_str_release(text);
    }
    BN_OK
}

static PROGRAM_HOST: bn_host_v1 = bn_host_v1::new(
    program_allows,
    program_console_write,
    program_console_flush,
    program_file_open,
    program_file_write,
    program_file_close,
    program_timestamp,
    program_invoke,
    program_arc_register,
    program_arc_resolve,
    program_arc_retain,
    program_arc_release,
    host_string_bytes,
    host_string_new,
    host_string_release,
    program_file_open_mode,
    program_file_read,
);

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
    if ctx.is_null() || report.is_null() {
        return;
    }
    // SAFETY: `report` was checked non-null and is owned by the caller's frame.
    unsafe { report.write(bn_report::empty()) };
    // SAFETY: `ctx` was checked non-null and is owned by the caller's frame.
    unsafe {
        ctx.write(bn_ctx::new(
            &raw const PROGRAM_HOST,
            std::ptr::null_mut(),
            report,
        ));
    }
}

/// The context a compiled program passes into a library call.
#[allow(
    unsafe_code,
    reason = "the returned pointer addresses this thread's slot"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_program_context() -> *const bn_ctx {
    PROGRAM.with(|slot| {
        let slot = &mut *slot.borrow_mut();
        slot.ctx.host = &raw const PROGRAM_HOST;
        slot.ctx.report = &raw mut slot.report;
        &raw const slot.ctx
    })
}

/// Installs or narrows the artifact ceiling and applies the environment
/// inputs (`policy::install_artifact_policy`), then makes this thread's program context, so
/// the slot exists before user code (`allows` still reads the live policy).
/// A malformed input is reported on stderr and returns `POLICY_INVALID`;
/// emitted `Start` then calls `bn_rt_policy_check`, which stops the process.
#[allow(unsafe_code, reason = "C ABI export called by emitted Start")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_policy_init(version: u32, ceiling: u64) -> i32 {
    let status = crate::policy::install_artifact_policy(version, ceiling);
    if status == crate::policy::POLICY_OK {
        let _ = bn_abi_program_context();
    }
    status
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
}

/// Copies this call's report into the thread-local the compiled `Error` reads,
/// then clears the report so its code is reset and its strings are freed.
/// A null context, a null report, or a success code (`0`) leaves that local alone.
#[allow(
    unsafe_code,
    reason = "reads and clears the report pointer of the context the caller passed"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_adopt_report(ctx: *const bn_ctx) {
    if ctx.is_null() {
        return;
    }
    let report = report_ptr(ctx);
    if report.is_null() {
        return;
    }
    let code = report_code(report);
    if code == BN_OK {
        // SAFETY: `report` is non-null and owned by the caller's frame.
        unsafe { bn_report_clear(report) };
        return;
    }
    let operation = report_text(field_operation(report));
    let message = report_text(field_message(report));
    let cause = report_text(field_cause(report));
    crate::set_error_report(code, &operation, message, cause);
    // SAFETY: `report` is non-null and owned by the caller's frame.
    unsafe { bn_report_clear(report) };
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

/// The report text, or empty when the pointer is null, unterminated, or not UTF-8.
#[allow(
    unsafe_code,
    reason = "reads bounded report text written by bn_report_set"
)]
fn report_text(text: *const c_char) -> String {
    // SAFETY: `text` is null or a NUL-terminated string owned by `bn_abi::report`.
    unsafe { bn_abi::bounded_text(text) }.unwrap_or_default()
}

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
    clippy::print_stderr,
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
    const MAX_PROVIDER_SYMBOLS: usize = 4096;
    if archive.is_null() || expected_hash.is_null() {
        std::process::exit(2);
    }
    // SAFETY: `archive` is a bounded NUL-terminated C string emitted by `bnc`.
    let Some(archive_str) = (unsafe { bn_abi::bounded_text(archive) }) else {
        std::process::exit(2);
    };
    let mut hash = [0u8; 32];
    // SAFETY: `expected_hash` points to a static 32-byte array emitted by `bnc`.
    let hash_slice = unsafe { std::slice::from_raw_parts(expected_hash, 32) };
    hash.copy_from_slice(hash_slice);

    let Ok(count) = usize::try_from(symbol_count) else {
        std::process::exit(2);
    };
    if count > MAX_PROVIDER_SYMBOLS {
        std::process::exit(2);
    }
    if count > 0
        && (symbol_names.is_null()
            || symbol_slots.is_null()
            || !symbol_names.is_aligned()
            || !symbol_slots.is_aligned())
    {
        std::process::exit(2);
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
            std::process::exit(2);
        }
        // SAFETY: each entry of `symbol_names` is a bounded NUL-terminated C string emitted by `bnc`.
        let Some(name) = (unsafe { bn_abi::bounded_text(ptr) }) else {
            std::process::exit(2);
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
    let configured_roots = crate::policy::native_roots();
    let loaded = match bn_native_loader::load_provider(
        native_home.as_deref(),
        &configured_roots,
        &request,
    ) {
        Ok(loaded) => loaded,
        Err(refusal) => {
            eprintln!("{}", bn_native_loader::format_diagnostic(&refusal));
            std::process::exit(2);
        }
    };

    for (name, &slot) in names.iter().zip(slot_ptrs.iter()) {
        if slot.is_null() || !slot.is_aligned() {
            continue;
        }
        let Some(sym) = loaded.symbol(name) else {
            std::process::exit(2);
        };
        // SAFETY: `slot` is an aligned emitted internal `ptr` global in this executable, written before `Start`.
        unsafe { slot.write(sym.as_ptr()) };
    }
}

#[cfg(test)]
#[path = "host_abi_tests.rs"]
mod tests;
