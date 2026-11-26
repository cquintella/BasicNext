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

use bn_abi::{BN_OK, BnLibraryDestructor, bn_ctx, bn_host_v1, bn_report};

use crate::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM, allows};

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

#[allow(unsafe_code, reason = "runtime capability CStr")]
extern "C" fn program_allows(_host: *mut c_void, capability: *const c_char) -> i32 {
    // SAFETY: `capability` is a NUL-terminated C string from the library call.
    let Some(name) = (unsafe { bn_abi::bounded_text(capability) }) else {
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

#[allow(unsafe_code, reason = "runtime console slice")]
extern "C" fn program_console_write(_host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        return HOST_REFUSED;
    };
    match crate::libc_write_stdout(slice) {
        Ok(()) => BN_OK,
        Err(error) => {
            bn_abi::set_last_host_io_error(error);
            HOST_REFUSED
        }
    }
}

extern "C" fn program_console_flush(_host: *mut c_void) -> i32 {
    match crate::libc_fflush() {
        Ok(()) => BN_OK,
        Err(error) => {
            bn_abi::set_last_host_io_error(error);
            HOST_REFUSED
        }
    }
}

#[allow(unsafe_code, reason = "runtime file open path")]
extern "C" fn program_file_open(_host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        return HOST_REFUSED;
    }
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let Some(text) = (unsafe { bn_abi::bounded_text(path) }) else {
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        return HOST_REFUSED;
    };
    if !allows(POLICY_FILESYSTEM) {
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        return HOST_REFUSED;
    }
    let opened =
        match crate::policy::open_path(Path::new(&text), crate::secure_fs::OpenMode::Append) {
            Ok(opened) => opened,
            Err(error) => {
                bn_abi::set_last_host_io_error(error);
                return HOST_REFUSED;
            }
        };
    let mut files = open_files();
    let handle = files.next;
    files.next = files.next.saturating_add(1);
    drop(files.files.insert(handle, opened));
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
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
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        return HOST_REFUSED;
    };
    let mut files = open_files();
    let Some(opened) = files.files.get_mut(&file) else {
        bn_abi::set_last_host_io_error(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        return HOST_REFUSED;
    };
    match opened.write_all(slice) {
        Ok(()) => BN_OK,
        Err(error) => {
            bn_abi::set_last_host_io_error(error);
            HOST_REFUSED
        }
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
        unsafe { bn_abi::bn_report_clear(report) };
        return;
    }
    let operation = report_text(field_operation(report));
    let message = report_text(field_message(report));
    let cause = report_text(field_cause(report));
    crate::set_error_report(code, &operation, message, cause);
    // SAFETY: `report` is non-null and owned by the caller's frame.
    unsafe { bn_abi::bn_report_clear(report) };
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
        assert_eq!(kept.code, BN_OK, "adopt_report must clear report.code");
        super::bn_abi_adopt_report(&raw const other_ctx);
        let (code, operation, _, _) = crate::take_error_report();
        assert_eq!(code, 7);
        assert_eq!(operation, "other-op");
        assert_eq!(other.code, BN_OK, "adopt_report must clear report.code");
    }

    #[test]
    fn file_open_refuses_when_filesystem_is_outside_the_ceiling() {
        let _guard = crate::policy::reset_for_tests();
        let path =
            std::env::temp_dir().join(format!("bn-abi-open-{}-ceiling.log", std::process::id()));
        let text = CString::new(path.to_string_lossy().as_bytes()).expect("path");
        assert_eq!(
            crate::policy::bn_rt_policy_init(
                crate::policy::POLICY_VERSION,
                crate::policy::POLICY_ALL
            ),
            crate::policy::POLICY_OK
        );
        let mut handle = 0u64;
        assert_eq!(
            super::program_file_open(std::ptr::null_mut(), text.as_ptr(), &raw mut handle),
            BN_OK,
            "the filesystem bit still opens"
        );
        assert!(path.exists(), "the granted open creates the file");
        assert_eq!(
            super::program_file_close(std::ptr::null_mut(), handle),
            BN_OK
        );
        std::fs::remove_file(&path).expect("remove the granted file");

        assert_eq!(
            crate::policy::bn_rt_policy_init(
                crate::policy::POLICY_VERSION,
                crate::policy::POLICY_ALL & !crate::POLICY_FILESYSTEM,
            ),
            crate::policy::POLICY_OK
        );
        let status = super::program_file_open(std::ptr::null_mut(), text.as_ptr(), &raw mut handle);
        let created = path.exists();
        if created {
            let _ = std::fs::remove_file(&path);
        }
        assert_ne!(
            status, BN_OK,
            "a ceiling without FileSystem refuses the open"
        );
        assert_eq!(
            bn_abi::take_last_host_io_error()
                .expect("last host io error")
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(!created, "the refused open does not create the file");

        drop(_guard);
        let _guard = crate::policy::reset_for_tests();
        let missing_dir = std::env::temp_dir()
            .join(format!("bn-abi-missing-dir-{}", std::process::id()))
            .join("missing.log");
        let missing_text = CString::new(missing_dir.to_string_lossy().as_bytes()).expect("path");
        let missing_status =
            super::program_file_open(std::ptr::null_mut(), missing_text.as_ptr(), &raw mut handle);
        assert_ne!(missing_status, BN_OK);
        assert_eq!(
            bn_abi::take_last_host_io_error()
                .expect("last host io error for missing directory")
                .kind(),
            std::io::ErrorKind::NotFound
        );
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
