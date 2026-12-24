use std::ffi::CString;

/// A write holds only its own file: while one file is busy (its lock
/// held, as by a slow write), a write to another file goes through.
#[test]
fn a_busy_file_does_not_hold_up_a_write_to_another() {
    let directory = std::env::temp_dir().join(format!("bn-rt-files-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create directory");
    let open = |name: &str| {
        let file = std::fs::File::create(directory.join(name)).expect("create file");
        super::program_files().insert(file).expect("a file handle")
    };
    let (busy, other) = (open("busy.log"), open("other.log"));
    let held = super::program_files().get(busy).expect("the busy file");
    let busy_guard = held.lock().expect("hold the busy file");
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let bytes = b"line\n";
        let status = (super::PROGRAM_HOST.file_write)(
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
    (super::PROGRAM_HOST.file_close)(std::ptr::null_mut(), busy);
    (super::PROGRAM_HOST.file_close)(std::ptr::null_mut(), other);
    let _ = std::fs::remove_dir_all(&directory);
}

use crate::bn_report_set;
use bn_abi::{BN_OK, bn_ctx, bn_report};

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
fn adopt_report_preserves_texts_when_code_is_zero() {
    let _ = crate::take_error_report();
    let mut report = bn_report::empty();
    let ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut report);
    let op = CString::new("Zero.Op").expect("operation");
    let msg = CString::new("zero-message").expect("message");
    let cause = CString::new("zero-cause").expect("cause");
    assert_eq!(
        bn_report_set(&raw const ctx, 0, op.as_ptr(), msg.as_ptr(), cause.as_ptr(),),
        BN_OK
    );
    super::bn_abi_adopt_report(&raw const ctx);
    let (code, operation, message, adopted_cause) = crate::take_error_report();
    assert_eq!(code, 0);
    assert_eq!(bn_abi::error_code(code), bn_abi::REPORT_FALLBACK_CODE);
    assert_eq!(operation, "Zero.Op");
    assert_eq!(message, "zero-message");
    assert_eq!(adopted_cause, "zero-cause");
    assert_eq!(report.code, BN_OK);
}

#[test]
fn program_context_init_clears_stale_error_report() {
    crate::set_error_report(9, "stale", "stale-msg", "stale-cause");
    let mut report = bn_report::empty();
    let mut ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
    super::bn_abi_program_context_init(&raw mut ctx, &raw mut report);
    assert_eq!(
        crate::take_error_report(),
        (0, String::new(), String::new(), String::new())
    );
    assert_eq!(report.code, BN_OK);
    assert_eq!(ctx.report, &raw mut report);
}

#[test]
fn file_open_refuses_when_filesystem_is_outside_the_ceiling() {
    let guard = crate::policy::reset_for_tests();
    let path = std::env::temp_dir().join(format!("bn-abi-open-{}-ceiling.log", std::process::id()));
    let text = CString::new(path.to_string_lossy().as_bytes()).expect("path");
    assert_eq!(
        super::bn_rt_policy_init(crate::policy::POLICY_VERSION, crate::policy::POLICY_ALL),
        crate::policy::POLICY_OK
    );
    let mut handle = 0u64;
    assert_eq!(
        (super::PROGRAM_HOST.file_open_append)(
            std::ptr::null_mut(),
            text.as_ptr(),
            &raw mut handle
        ),
        BN_OK,
        "the filesystem bit still opens"
    );
    assert!(path.exists(), "the granted open creates the file");
    assert_eq!(
        (super::PROGRAM_HOST.file_close)(std::ptr::null_mut(), handle),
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
    let status = (super::PROGRAM_HOST.file_open_append)(
        std::ptr::null_mut(),
        text.as_ptr(),
        &raw mut handle,
    );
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
    let missing_status = (super::PROGRAM_HOST.file_open_append)(
        std::ptr::null_mut(),
        missing_text.as_ptr(),
        &raw mut handle,
    );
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

    assert_eq!(
        super::bn_rt_policy_init(
            crate::policy::POLICY_VERSION,
            crate::policy::POLICY_ALL & !crate::policy::POLICY_CONSOLE,
        ),
        crate::policy::POLICY_OK
    );
    assert_ne!(call_allows(ctx, &console), BN_OK);
    assert_eq!(
        (super::PROGRAM_HOST.console_write)(std::ptr::null_mut(), b"hi".as_ptr(), 2),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    assert_eq!(
        (super::PROGRAM_HOST.console_flush)(std::ptr::null_mut()),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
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

#[test]
fn host_string_services_preserve_embedded_nul_and_refuse_invalid_inputs() {
    const CHILD: &str = "BN_HOST_STRING_LIVE_COUNT_CHILD";
    const NAME: &str =
        "host_abi::tests::host_string_services_preserve_embedded_nul_and_refuse_invalid_inputs";
    if std::env::var_os(CHILD).is_none() {
        let result = crate::string::reexec::run_exact_child(NAME, CHILD);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    check_host_string_services();
}

#[allow(
    unsafe_code,
    reason = "tests host_string_bytes, host_string_new, and host_string_release across the C ABI"
)]
fn check_host_string_services() {
    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let before = crate::string::live_string_count();

    // Empty string round trip (null source pointer with length 0 is valid).
    let mut empty_ptr = std::ptr::null_mut();
    assert_eq!(
        (table.string_new)(context, std::ptr::null(), 0, &raw mut empty_ptr),
        BN_OK,
        "empty string allocation must succeed"
    );
    assert!(
        !empty_ptr.is_null(),
        "empty string pointer must be non-null"
    );
    let mut view_ptr = std::ptr::null();
    let mut view_len = 99_u64;
    assert_eq!(
        (table.string_bytes)(context, empty_ptr, &raw mut view_ptr, &raw mut view_len),
        BN_OK,
        "empty string view must succeed"
    );
    assert_eq!(view_len, 0, "empty string view length must be 0");
    assert_eq!((table.string_release)(context, empty_ptr), BN_OK);

    // Embedded-NUL string round trip.
    let raw = b"a\0b\0c";
    let mut nul_ptr = std::ptr::null_mut();
    assert_eq!(
        (table.string_new)(
            context,
            raw.as_ptr(),
            i64::try_from(raw.len()).expect("len fits i64"),
            &raw mut nul_ptr,
        ),
        BN_OK,
        "embedded-NUL string allocation must succeed"
    );
    assert_eq!(
        (table.string_bytes)(context, nul_ptr, &raw mut view_ptr, &raw mut view_len),
        BN_OK,
        "embedded-NUL view must succeed"
    );
    assert_eq!(view_len, 5, "embedded-NUL length must include NUL bytes");
    // SAFETY: `view_ptr` borrows the live `nul_ptr` payload for `view_len` bytes.
    let viewed = unsafe { std::slice::from_raw_parts(view_ptr, 5) };
    assert_eq!(viewed, raw, "embedded-NUL bytes must match verbatim");
    assert_eq!((table.string_release)(context, nul_ptr), BN_OK);

    // Invalid inputs must fail without allocating.
    let mut bad_out = std::ptr::null_mut();
    let invalid_utf8 = [0xFF_u8, 0xFE_u8];
    assert_eq!(
        (table.string_new)(context, invalid_utf8.as_ptr(), 2, &raw mut bad_out),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "invalid UTF-8 must be refused"
    );
    assert!(bad_out.is_null(), "failed string_new must keep out null");
    assert_eq!(
        (table.string_new)(context, raw.as_ptr(), -1, &raw mut bad_out),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "negative length must be refused"
    );
    assert_eq!(
        (table.string_new)(
            context,
            raw.as_ptr(),
            i64::try_from(bn_abi::HOST_STRING_MAX_BYTES + 1).expect("fits i64"),
            &raw mut bad_out,
        ),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "length above HOST_STRING_MAX_BYTES must be refused"
    );
    assert_eq!(
        (table.string_new)(context, std::ptr::null(), 1, &raw mut bad_out),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "null bytes with positive length must be refused"
    );
    assert_eq!(
        (table.string_new)(context, raw.as_ptr(), 5, std::ptr::null_mut()),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "null out pointer must be refused"
    );
    assert_eq!(
        (table.string_bytes)(
            context,
            std::ptr::null(),
            &raw mut view_ptr,
            &raw mut view_len
        ),
        bn_abi::HOST_ERR_INVALID_INPUT,
        "null text must be refused"
    );
    assert_eq!(
        (table.string_release)(context, std::ptr::null_mut()),
        BN_OK,
        "releasing null is a no-op"
    );
    assert_eq!(
        crate::string::live_string_count(),
        before,
        "live string count must return to initial after release and failed calls"
    );
}

#[allow(
    unsafe_code,
    reason = "tests ARC library payload registration, resolution, retain, and single destruction"
)]
#[test]
fn host_arc_services_destroy_payload_once_and_refuse_invalid_class_or_dead_handle() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    extern "C" fn count_destroy(payload: *mut std::ffi::c_void) {
        if !payload.is_null() {
            // SAFETY: `payload` points to the test's `AtomicUsize` counter alive until test exit.
            let counter = unsafe { &*payload.cast::<AtomicUsize>() };
            counter.fetch_add(1, Ordering::AcqRel);
        }
    }

    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let destroyed = AtomicUsize::new(0);
    let payload = std::ptr::from_ref(&destroyed)
        .cast_mut()
        .cast::<std::ffi::c_void>();

    // Null or empty class names must be refused.
    assert_eq!(
        (table.arc_register)(context, std::ptr::null(), payload, Some(count_destroy)),
        0,
        "null class must be refused"
    );
    assert_eq!(
        (table.arc_register)(context, c"".as_ptr(), payload, Some(count_destroy)),
        0,
        "empty class must be refused"
    );

    let handle = (table.arc_register)(context, c"Test.Box".as_ptr(), payload, Some(count_destroy));
    assert_ne!(handle, 0, "valid registration returns non-zero handle");
    assert_eq!(
        (table.arc_resolve)(context, handle, c"Test.Box".as_ptr()),
        payload,
        "matching class resolves payload"
    );
    assert!(
        (table.arc_resolve)(context, handle, c"Test.Other".as_ptr()).is_null(),
        "wrong class must return null"
    );
    assert_eq!((table.arc_retain)(context, handle), 0, "retain succeeds");
    assert_eq!(
        (table.arc_release)(context, handle),
        0,
        "first release drops count 2->1"
    );
    assert_eq!(
        destroyed.load(Ordering::Acquire),
        0,
        "destructor must not run while alias remains"
    );
    assert_eq!(
        (table.arc_release)(context, handle),
        0,
        "final release destroys payload"
    );
    assert_eq!(
        destroyed.load(Ordering::Acquire),
        1,
        "destructor must run exactly once on final release"
    );
    assert!(
        (table.arc_resolve)(context, handle, c"Test.Box".as_ptr()).is_null(),
        "released handle must resolve to null"
    );
    assert_eq!(
        (table.arc_release)(context, handle),
        -1,
        "releasing dead handle must fail"
    );
    assert_eq!(
        destroyed.load(Ordering::Acquire),
        1,
        "destructor must not run a second time"
    );
}

#[allow(
    unsafe_code,
    reason = "tests file_open and file_read host-table slots under policy"
)]
#[test]
fn host_file_open_and_read_obey_policy_and_leave_no_open_handle_on_refusal() {
    let _guard = crate::policy::reset_for_tests();
    let dir = std::env::temp_dir().join(format!("bn-host-abi-fs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let target = dir.join("sample.txt");
    std::fs::write(&target, "hello").expect("seed file");
    let path_cstr = CString::new(target.to_string_lossy().as_bytes()).expect("cstr path");

    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let open_before = super::program_files().len();

    // Authorized read succeeds and closes cleanly.
    let mut handle = 0_u64;
    assert_eq!(
        (table.file_open)(
            context,
            path_cstr.as_ptr(),
            bn_abi::BN_FILE_OPEN_READ,
            &raw mut handle
        ),
        BN_OK
    );
    assert_ne!(handle, 0);
    let mut buf = [0_u8; 16];
    let mut read_count = -1_i64;
    assert_eq!(
        (table.file_read)(context, handle, buf.as_mut_ptr(), 16, &raw mut read_count),
        BN_OK
    );
    assert_eq!(read_count, 5);
    assert_eq!(&buf[..5], b"hello");
    assert_eq!((table.file_close)(context, handle), BN_OK);
    assert_eq!(super::program_files().len(), open_before);

    // Invalid mode clears handle and refuses without opening.
    handle = 777;
    assert_eq!(
        (table.file_open)(context, path_cstr.as_ptr(), 99, &raw mut handle),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(handle, 0);
    assert_eq!(super::program_files().len(), open_before);

    // Deny ceiling refuses both read and write with zero handle and unchanged file.
    assert_eq!(
        super::bn_rt_policy_init(
            crate::policy::POLICY_VERSION,
            crate::policy::POLICY_ALL & !crate::POLICY_FILESYSTEM,
        ),
        crate::policy::POLICY_OK
    );
    for mode in [bn_abi::BN_FILE_OPEN_READ, bn_abi::BN_FILE_OPEN_WRITE] {
        handle = 555;
        assert_eq!(
            (table.file_open)(context, path_cstr.as_ptr(), mode, &raw mut handle),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
        assert_eq!(handle, 0);
        assert_eq!(super::program_files().len(), open_before);
    }
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "hello");
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests file_create_private and file_discard host-table slots of a compiled program"
)]
#[test]
fn host_private_file_is_published_only_by_close() {
    let _guard = crate::policy::reset_for_tests();
    let mut dir = None;
    for index in 0..crate::host_table_abi::MAX_OPEN_LIBRARY_FILES {
        let candidate = std::env::temp_dir().join(format!(
            "bn-host-abi-publish-{}-{index}",
            std::process::id()
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                dir = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create temp directory: {error}"),
        }
    }
    let dir = dir.expect("available temporary directory");
    let path = dir.join("result.bin");
    let destination = CString::new(path.to_string_lossy().as_bytes()).expect("cstr");
    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let mut file = 0;
    assert_eq!(
        (table.file_create_private)(context, destination.as_ptr(), &raw mut file),
        BN_OK
    );
    assert_eq!(
        (table.file_write)(context, file, b"complete".as_ptr(), 8),
        BN_OK
    );
    assert!(!path.exists(), "private output is visible before close");
    assert_eq!((table.file_close)(context, file), BN_OK);
    assert_eq!(
        std::fs::read_to_string(&path).expect("published file"),
        "complete"
    );
    assert_eq!(std::fs::read_dir(&dir).expect("directory").count(), 1);

    let occupied_path = dir.join("occupied-at-close.bin");
    let occupied = CString::new(occupied_path.to_string_lossy().as_bytes()).expect("cstr");
    assert_eq!(
        (table.file_create_private)(context, occupied.as_ptr(), &raw mut file),
        BN_OK
    );
    assert!(!occupied_path.exists());
    std::fs::write(&occupied_path, b"existing output").expect("create competing output");
    assert_eq!(
        (table.file_close)(context, file),
        bn_abi::HOST_ERR_ALREADY_EXISTS
    );
    assert_eq!(
        std::fs::read_to_string(&occupied_path).expect("untouched output"),
        "existing output"
    );
    assert_eq!(std::fs::read_dir(&dir).expect("directory").count(), 2);
    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[allow(
    unsafe_code,
    reason = "tests file_create_private and file_discard host-table slots of a compiled program"
)]
#[test]
fn host_private_files_are_exclusive_bounded_and_discarded_only_when_created_private() {
    let _guard = crate::policy::reset_for_tests();
    let dir = std::env::temp_dir().join(format!("bn-host-abi-private-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let cstr =
        |name: &str| CString::new(dir.join(name).to_string_lossy().as_bytes()).expect("cstr");

    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let open_before = super::program_files().len();

    let mut handle = 777_u64;
    let path = cstr("sealed.bin");
    assert_eq!(
        (table.file_create_private)(context, path.as_ptr(), &raw mut handle),
        BN_OK
    );
    assert_ne!(handle, 0);
    assert_eq!(
        (table.file_write)(context, handle, b"abc".as_ptr(), 3),
        BN_OK
    );
    let occupied_path = cstr("occupied.bin");
    std::fs::write(dir.join("occupied.bin"), "keep").expect("seed occupied destination");
    let mut again = 777_u64;
    assert_eq!(
        (table.file_create_private)(context, occupied_path.as_ptr(), &raw mut again),
        bn_abi::HOST_ERR_ALREADY_EXISTS
    );
    assert_eq!(again, 0);
    assert_eq!((table.file_discard)(context, handle), BN_OK);
    assert!(!dir.join("sealed.bin").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("occupied.bin")).expect("read existing"),
        "keep"
    );
    assert_eq!(super::program_files().len(), open_before);

    // A file_open handle is refused by file_discard and the file stays.
    std::fs::write(dir.join("plain.txt"), "keep").expect("seed");
    let plain = cstr("plain.txt");
    let mut opened = 0_u64;
    assert_eq!(
        (table.file_open)(
            context,
            plain.as_ptr(),
            bn_abi::BN_FILE_OPEN_READ,
            &raw mut opened
        ),
        BN_OK
    );
    assert_eq!(
        (table.file_discard)(context, opened),
        bn_abi::HOST_ERR_BROKEN_PIPE
    );
    assert_eq!((table.file_close)(context, opened), BN_OK);
    assert_eq!(
        std::fs::read_to_string(dir.join("plain.txt")).expect("read"),
        "keep"
    );

    // The bound of 256 library files: past it, nothing is created.
    let mut held = Vec::new();
    for index in 0..(crate::host_table_abi::MAX_OPEN_LIBRARY_FILES - open_before) {
        let mut slot = 0_u64;
        let name = cstr(&format!("f{index}.bin"));
        assert_eq!(
            (table.file_create_private)(context, name.as_ptr(), &raw mut slot),
            BN_OK
        );
        held.push(slot);
    }
    let mut over = 777_u64;
    let past = cstr("past.bin");
    assert_eq!(
        (table.file_create_private)(context, past.as_ptr(), &raw mut over),
        bn_abi::HOST_ERR_OTHER
    );
    assert_eq!(over, 0);
    assert!(!dir.join("past.bin").exists(), "no file past the bound");
    for slot in held {
        assert_eq!((table.file_discard)(context, slot), BN_OK);
    }
    assert_eq!(super::program_files().len(), open_before);

    // A filesystem-denying ceiling refuses creation.
    assert_eq!(
        super::bn_rt_policy_init(
            crate::policy::POLICY_VERSION,
            crate::policy::POLICY_ALL & !crate::POLICY_FILESYSTEM,
        ),
        crate::policy::POLICY_OK
    );
    let mut denied = 777_u64;
    assert_eq!(
        (table.file_create_private)(context, path.as_ptr(), &raw mut denied),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    assert_eq!(denied, 0);
    assert!(!dir.join("sealed.bin").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests the path_authorize host-table slot of a compiled program"
)]
#[test]
fn host_path_authorize_answers_with_the_live_file_policy_and_keeps_nothing() {
    use crate::policy::{FsPolicy, Policy};
    use crate::secure_fs::RootedDir;

    let guard = crate::policy::reset_for_tests();
    let dir = std::env::temp_dir().join(format!("bn-host-abi-authorize-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let inside = dir.join("inside");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&inside).expect("create inside");
    std::fs::create_dir_all(&outside).expect("create outside");
    let cstr =
        |path: &std::path::Path| CString::new(path.to_string_lossy().as_bytes()).expect("cstr");

    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);
    let open_before = super::program_files().len();
    let database = cstr(&inside.join("app.db"));

    // Unrestricted: read and write are allowed; nothing is created or held.
    assert_eq!((table.path_authorize)(context, database.as_ptr(), 0), BN_OK);
    assert_eq!((table.path_authorize)(context, database.as_ptr(), 1), BN_OK);
    assert!(!inside.join("app.db").exists());
    assert_eq!(super::program_files().len(), open_before);

    // Malformed input.
    let empty = CString::new("").expect("cstr");
    assert_eq!(
        (table.path_authorize)(context, std::ptr::null(), 0),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(
        (table.path_authorize)(context, empty.as_ptr(), 0),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(
        (table.path_authorize)(context, database.as_ptr(), 2),
        bn_abi::HOST_ERR_INVALID_INPUT
    );

    // A read-only policy allows reads and refuses writes.
    let mut read_only = Policy::unrestricted();
    read_only.fs_mut().set_read_only();
    crate::policy::install(&read_only);
    assert_eq!((table.path_authorize)(context, database.as_ptr(), 0), BN_OK);
    assert_eq!(
        (table.path_authorize)(context, database.as_ptr(), 1),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );

    // Roots: inside is allowed, outside is refused, and a symbolic link in a
    // directory of the path is resolved before the answer.
    let mut rooted = Policy::unrestricted();
    *rooted.fs_mut() = FsPolicy::rooted(
        vec![RootedDir::new(&inside).expect("read root")],
        vec![RootedDir::new(&inside).expect("write root")],
    );
    crate::policy::install(&rooted);
    assert_eq!((table.path_authorize)(context, database.as_ptr(), 1), BN_OK);
    let elsewhere = cstr(&outside.join("app.db"));
    assert_eq!(
        (table.path_authorize)(context, elsewhere.as_ptr(), 0),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, inside.join("link")).expect("symlink");
        let through_link = cstr(&inside.join("link").join("app.db"));
        assert_eq!(
            (table.path_authorize)(context, through_link.as_ptr(), 1),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
    }

    // A filesystem-denying ceiling refuses every path.
    crate::policy::install(&Policy::unrestricted());
    assert_eq!(
        super::bn_rt_policy_init(
            crate::policy::POLICY_VERSION,
            crate::policy::POLICY_ALL & !crate::POLICY_FILESYSTEM,
        ),
        crate::policy::POLICY_OK
    );
    assert_eq!(
        (table.path_authorize)(context, database.as_ptr(), 0),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    assert_eq!(super::program_files().len(), open_before);
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(
    unsafe_code,
    reason = "tests file_seek, dir_create_all, and file_create_staged slots of a compiled program"
)]
#[test]
#[allow(
    clippy::too_many_lines,
    clippy::disallowed_methods,
    reason = "one file through its whole life; the test reads what the policy let the host write"
)]
fn file_seek_dir_create_all_and_file_create_staged_follow_policy() {
    use crate::policy::Policy;

    let guard = crate::policy::reset_for_tests();
    let dir = std::env::temp_dir().join(format!("bn-rt-file-slots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let cstr = |path: &std::path::Path| {
        std::ffi::CString::new(path.to_string_lossy().as_bytes()).expect("cstr path")
    };
    let ctx = super::bn_abi_program_context();
    let table = host_table(host_ptr(ctx));
    let context = host_context(ctx);

    // 1. dir_create_all creates nested dirs and is idempotent.
    let nested = dir.join("a").join("b").join("c");
    let nested_c = cstr(&nested);
    assert_eq!((table.dir_create_all)(context, nested_c.as_ptr()), BN_OK);
    assert!(nested.is_dir());
    assert_eq!((table.dir_create_all)(context, nested_c.as_ptr()), BN_OK);

    // 2. file_create_staged(replace=0) creates new, supports write + seek + read, publishes on close.
    let target = nested.join("data.bin");
    let target_c = cstr(&target);
    let mut handle = 0u64;
    assert_eq!(
        (table.file_create_staged)(context, target_c.as_ptr(), 0, &raw mut handle),
        BN_OK
    );
    assert_ne!(handle, 0);
    let payload = b"abcdefghij";
    assert_eq!(
        (table.file_write)(
            context,
            handle,
            payload.as_ptr(),
            i64::try_from(payload.len()).expect("a short buffer")
        ),
        BN_OK
    );
    let mut pos = 999u64;
    assert_eq!(
        (table.file_seek)(context, handle, 3, bn_abi::BN_SEEK_START, &raw mut pos),
        BN_OK
    );
    assert_eq!(pos, 3);
    let mut buf = [0u8; 4];
    let mut read_len = 0i64;
    assert_eq!(
        (table.file_read)(
            context,
            handle,
            buf.as_mut_ptr(),
            i64::try_from(buf.len()).expect("a short buffer"),
            &raw mut read_len
        ),
        BN_OK
    );
    assert_eq!(read_len, 4);
    assert_eq!(&buf, b"defg");
    assert_eq!(
        (table.file_seek)(context, handle, -2, bn_abi::BN_SEEK_END, &raw mut pos),
        BN_OK
    );
    assert_eq!(pos, 8);
    // Invalid whence and negative START offset fail with INVALID_INPUT.
    assert_eq!(
        (table.file_seek)(context, handle, -1, bn_abi::BN_SEEK_START, &raw mut pos),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!(pos, 0);
    assert_eq!(
        (table.file_seek)(context, handle, 0, 99, &raw mut pos),
        bn_abi::HOST_ERR_INVALID_INPUT
    );
    assert_eq!((table.file_close)(context, handle), BN_OK);
    assert_eq!(std::fs::read(&target).expect("read published"), payload);

    // 3. file_create_staged(replace=0) refuses existing; replace=1 atomically replaces on close,
    //    and file_discard leaves original intact.
    let mut handle2 = 0u64;
    assert_eq!(
        (table.file_create_staged)(context, target_c.as_ptr(), 0, &raw mut handle2),
        bn_abi::HOST_ERR_ALREADY_EXISTS
    );
    assert_eq!(handle2, 0);

    assert_eq!(
        (table.file_create_staged)(context, target_c.as_ptr(), 1, &raw mut handle2),
        BN_OK
    );
    let discarded = b"discarded";
    assert_eq!(
        (table.file_write)(
            context,
            handle2,
            discarded.as_ptr(),
            i64::try_from(discarded.len()).expect("a short buffer")
        ),
        BN_OK
    );
    assert_eq!((table.file_discard)(context, handle2), BN_OK);
    assert_eq!(std::fs::read(&target).expect("original intact"), payload);

    let mut handle3 = 0u64;
    assert_eq!(
        (table.file_create_staged)(context, target_c.as_ptr(), 1, &raw mut handle3),
        BN_OK
    );
    let replaced = b"NEW-CONTENT";
    assert_eq!(
        (table.file_write)(
            context,
            handle3,
            replaced.as_ptr(),
            i64::try_from(replaced.len()).expect("a short buffer")
        ),
        BN_OK
    );
    assert_eq!((table.file_close)(context, handle3), BN_OK);
    assert_eq!(std::fs::read(&target).expect("replaced"), replaced);

    // 4. Symlink replacement is refused.
    #[cfg(unix)]
    {
        let link = nested.join("sym.bin");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        let link_c = cstr(&link);
        let mut sym_handle = 99u64;
        assert_eq!(
            (table.file_create_staged)(context, link_c.as_ptr(), 1, &raw mut sym_handle),
            bn_abi::HOST_ERR_PERMISSION_DENIED
        );
        assert_eq!(sym_handle, 0);
    }

    // 5. Read-only policy refuses dir_create_all and file_create_staged.
    let mut ro = Policy::unrestricted();
    ro.fs_mut().set_read_only();
    crate::policy::install(&ro);
    let denied_dir = cstr(&dir.join("denied"));
    assert_eq!(
        (table.dir_create_all)(context, denied_dir.as_ptr()),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    let mut denied_handle = 77u64;
    assert_eq!(
        (table.file_create_staged)(context, target_c.as_ptr(), 1, &raw mut denied_handle),
        bn_abi::HOST_ERR_PERMISSION_DENIED
    );
    assert_eq!(denied_handle, 0);

    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}
