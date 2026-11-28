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
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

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
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    match crate::c_stdio::libc_write_stdout(slice) {
        Ok(()) => BN_OK,
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

extern "C" fn program_console_flush(_host: *mut c_void) -> i32 {
    match crate::libc_fflush() {
        Ok(()) => BN_OK,
        Err(error) => bn_abi::host_status_from_io_error(&error),
    }
}

#[allow(unsafe_code, reason = "runtime file open path")]
extern "C" fn program_file_open(_host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    }
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let Some(text) = (unsafe { bn_abi::bounded_text(path) }) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    if !allows(POLICY_FILESYSTEM) {
        return bn_abi::HOST_ERR_PERMISSION_DENIED;
    }
    let opened =
        match crate::policy::open_path(Path::new(&text), crate::secure_fs::OpenMode::Append) {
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

    /// A write holds only its own file: while one file is busy (its lock
    /// held, as by a slow write), a write to another file goes through.
    #[test]
    fn a_busy_file_does_not_hold_up_a_write_to_another() {
        let directory = std::env::temp_dir().join(format!("bn-rt-files-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("create directory");
        let open = |name: &str| {
            let file = std::fs::File::create(directory.join(name)).expect("create file");
            let mut files = super::open_files();
            let handle = files.next;
            files.next += 1;
            files
                .files
                .insert(handle, std::sync::Arc::new(std::sync::Mutex::new(file)));
            handle
        };
        let (busy, other) = (open("busy.log"), open("other.log"));
        let held = std::sync::Arc::clone(&super::open_files().files[&busy]);
        let busy_guard = held.lock().expect("hold the busy file");
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let bytes = b"line\n";
            let status = super::program_file_write(
                std::ptr::null_mut(),
                other,
                bytes.as_ptr(),
                i64::try_from(bytes.len()).expect("length"),
            );
            let _ = sent.send(status);
        });
        let status = received
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the other file's write went through");
        assert_eq!(status, BN_OK);
        drop(busy_guard);
        super::program_file_close(std::ptr::null_mut(), busy);
        super::program_file_close(std::ptr::null_mut(), other);
        let _ = std::fs::remove_dir_all(&directory);
    }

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
        let guard = crate::policy::reset_for_tests();
        let path =
            std::env::temp_dir().join(format!("bn-abi-open-{}-ceiling.log", std::process::id()));
        let text = CString::new(path.to_string_lossy().as_bytes()).expect("path");
        assert_eq!(
            super::bn_rt_policy_init(crate::policy::POLICY_VERSION, crate::policy::POLICY_ALL),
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
            super::bn_rt_policy_init(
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
            bn_abi::io_error_from_host_status(status, std::io::ErrorKind::Other).kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(!created, "the refused open does not create the file");

        drop(guard);
        let _guard = crate::policy::reset_for_tests();
        let missing_dir = std::env::temp_dir()
            .join(format!("bn-abi-missing-dir-{}", std::process::id()))
            .join("missing.log");
        let missing_text = CString::new(missing_dir.to_string_lossy().as_bytes()).expect("path");
        let missing_status =
            super::program_file_open(std::ptr::null_mut(), missing_text.as_ptr(), &raw mut handle);
        assert_ne!(missing_status, BN_OK);
        assert_eq!(
            bn_abi::io_error_from_host_status(missing_status, std::io::ErrorKind::PermissionDenied)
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
