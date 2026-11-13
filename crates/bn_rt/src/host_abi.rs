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
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use bn_abi::{BN_OK, MAX_REPORT_TEXT_BYTES, bn_ctx, bn_host_v1, bn_report};

use crate::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM, allows};

/// The longest capability name or path a host callback will read.
const HOST_TEXT_MAX_BYTES: usize = MAX_REPORT_TEXT_BYTES;
/// The most bytes one console or file write accepts.
const HOST_TRANSFER_MAX_BYTES: usize = 1024 * 1024;
/// A host callback refused the operation.
const HOST_REFUSED: i32 = 1;
/// Capability a descriptor names with `uses Console`.
const CAPABILITY_CONSOLE: &str = "Console";
/// Capability a descriptor names with `uses FileSystem`.
const CAPABILITY_FILESYSTEM: &str = "FileSystem";

struct OpenFiles {
    next: u64,
    files: HashMap<u64, File>,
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

/// A NUL-terminated host string, or `None` when it has no terminator in
/// [`HOST_TEXT_MAX_BYTES`] or is not UTF-8. A null pointer is empty.
#[allow(unsafe_code, reason = "a C string has no safe bounded read")]
fn host_text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return Some(String::new());
    }
    let bytes = text.cast::<u8>();
    let mut owned = Vec::new();
    for index in 0..=HOST_TEXT_MAX_BYTES {
        // SAFETY: `index` stays inside the bound this function documents.
        let at = unsafe { bytes.add(index) };
        // SAFETY: one byte at that index. The scan does not read any further.
        let byte = unsafe { at.read() };
        if byte == 0 {
            return String::from_utf8(owned).ok();
        }
        if index == HOST_TEXT_MAX_BYTES {
            return None;
        }
        owned.push(byte);
    }
    None
}

fn transfer_count(length: i64) -> Option<usize> {
    let count = usize::try_from(length).ok()?;
    (count <= HOST_TRANSFER_MAX_BYTES).then_some(count)
}

extern "C" fn program_allows(_host: *mut c_void, capability: *const c_char) -> i32 {
    let Some(name) = host_text(capability) else {
        return HOST_REFUSED;
    };
    let granted = if name == CAPABILITY_CONSOLE {
        allows(POLICY_CONSOLE)
    } else if name == CAPABILITY_FILESYSTEM {
        allows(POLICY_FILESYSTEM)
    } else {
        false
    };
    if granted { BN_OK } else { HOST_REFUSED }
}

extern "C" fn program_console_write(_host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    let slice = read_bytes(bytes, count);
    crate::libc_write_stdout(slice).map_or(HOST_REFUSED, |()| BN_OK)
}

#[allow(unsafe_code, reason = "reads the byte span the host callback received")]
fn read_bytes<'a>(bytes: *const u8, count: usize) -> &'a [u8] {
    if count == 0 {
        return &[];
    }
    // SAFETY: `count` is non-zero and at most `HOST_TRANSFER_MAX_BYTES`. The
    // caller rejected a null pointer for a non-zero count.
    unsafe { std::slice::from_raw_parts(bytes, count) }
}

extern "C" fn program_console_flush(_host: *mut c_void) -> i32 {
    crate::libc_fflush().map_or(HOST_REFUSED, |()| BN_OK)
}

#[allow(unsafe_code, reason = "writes the file handle into the caller's slot")]
extern "C" fn program_file_open(_host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        return HOST_REFUSED;
    }
    let Some(text) = host_text(path) else {
        return HOST_REFUSED;
    };
    let opened = crate::policy::open_path(Path::new(&text), crate::secure_fs::OpenMode::Append);
    let Ok(opened) = opened else {
        return HOST_REFUSED;
    };
    let mut files = open_files();
    let handle = files.next;
    files.next = files.next.saturating_add(1);
    drop(files.files.insert(handle, opened));
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
}

extern "C" fn program_file_write(
    _host: *mut c_void,
    file: u64,
    bytes: *const u8,
    length: i64,
) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    let mut files = open_files();
    let Some(opened) = files.files.get_mut(&file) else {
        return HOST_REFUSED;
    };
    let slice = read_bytes(bytes, count);
    opened.write_all(slice).map_or(HOST_REFUSED, |()| BN_OK)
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

struct ProgramSlot {
    host: bn_host_v1,
    report: bn_report,
    ctx: bn_ctx,
}

fn program_slot() -> ProgramSlot {
    let host = bn_host_v1::new(
        program_allows,
        program_console_write,
        program_console_flush,
        program_file_open,
        program_file_write,
        program_file_close,
        program_timestamp,
        program_invoke,
    );
    ProgramSlot {
        host,
        report: bn_report::empty(),
        ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
    }
}

thread_local! {
    static PROGRAM: RefCell<ProgramSlot> = RefCell::new(program_slot());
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
        slot.ctx.host = &raw const slot.host;
        slot.ctx.report = &raw mut slot.report;
        &raw const slot.ctx
    })
}

/// Copies this call's report into the thread-local the compiled `Error` reads.
/// A null context, a null report, or a success code (`0`) leaves that local alone.
#[allow(
    unsafe_code,
    reason = "reads the report pointer of the context the caller passed"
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
        return;
    }
    let operation = report_text(field_operation(report));
    let message = report_text(field_message(report));
    let cause = report_text(field_cause(report));
    crate::set_error_report(code, &operation, message, cause);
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
fn report_text(text: *const c_char) -> String {
    host_text(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;

    use bn_abi::{BN_OK, bn_ctx, bn_report, bn_report_set};

    #[test]
    fn adopt_report_reads_this_context_and_ignores_another() {
        crate::set_error_report(9, "stale", "stale-message", "stale-cause");
        let mut success = bn_report::empty();
        let success_ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut success);
        super::bn_abi_adopt_report(std::ptr::null());
        super::bn_abi_adopt_report(&raw const success_ctx);
        let (code, operation, _, _) = crate::take_error_report();
        assert_eq!(
            code, 9,
            "a null context and a success report leave the local"
        );
        assert_eq!(operation, "stale");

        let mut kept = bn_report::empty();
        let mut other = bn_report::empty();
        let kept_ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut kept);
        let other_ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut other);
        let kept_op = CString::new("kept-op").expect("operation");
        let kept_message = CString::new("kept-message").expect("message");
        let kept_cause = CString::new("kept-cause").expect("cause");
        let other_op = CString::new("other-op").expect("operation");
        let other_message = CString::new("other-message").expect("message");
        let other_cause = CString::new("other-cause").expect("cause");
        assert_eq!(
            bn_report_set(
                &raw const kept_ctx,
                4,
                kept_op.as_ptr(),
                kept_message.as_ptr(),
                kept_cause.as_ptr(),
            ),
            BN_OK
        );
        assert_eq!(
            bn_report_set(
                &raw const other_ctx,
                7,
                other_op.as_ptr(),
                other_message.as_ptr(),
                other_cause.as_ptr(),
            ),
            BN_OK
        );
        super::bn_abi_adopt_report(&raw const kept_ctx);
        let (code, operation, message, cause) = crate::take_error_report();
        assert_eq!(code, 4);
        assert_eq!(operation, "kept-op");
        assert_eq!(message, "kept-message");
        assert_eq!(cause, "kept-cause");
        super::bn_abi_adopt_report(&raw const other_ctx);
        let (code, operation, _, _) = crate::take_error_report();
        assert_eq!(code, 7);
        assert_eq!(operation, "other-op");
    }

    #[test]
    fn program_context_allows_console_and_refuses_an_unknown_name() {
        let _guard = crate::policy::reset_for_tests();
        let ctx = super::bn_abi_program_context();
        let console = CString::new("Console").expect("capability");
        let unknown = CString::new("Other").expect("capability");
        assert_eq!(call_allows(ctx, &console), BN_OK);
        assert_ne!(call_allows(ctx, &unknown), BN_OK);
    }

    fn call_allows(ctx: *const bn_ctx, name: &CString) -> i32 {
        let host = host_ptr(ctx);
        let table = host_table(host);
        let context = host_context(ctx);
        (table.allows)(context, name.as_ptr())
    }

    #[allow(
        unsafe_code,
        reason = "the test reads the host pointer of a live context"
    )]
    fn host_ptr(ctx: *const bn_ctx) -> *const bn_abi::bn_host_v1 {
        // SAFETY: `bn_abi_program_context` just published this slot.
        unsafe { (*ctx).host }
    }

    #[allow(
        unsafe_code,
        reason = "the test copies the host table of a live context"
    )]
    fn host_table(host: *const bn_abi::bn_host_v1) -> bn_abi::bn_host_v1 {
        // SAFETY: the program context's host pointer is non-null after publication.
        unsafe { *host }
    }

    #[allow(
        unsafe_code,
        reason = "the test reads the host context of a live context"
    )]
    fn host_context(ctx: *const bn_ctx) -> *mut std::ffi::c_void {
        // SAFETY: `ctx` is the pointer `bn_abi_program_context` just returned.
        unsafe { (*ctx).host_context }
    }
}
