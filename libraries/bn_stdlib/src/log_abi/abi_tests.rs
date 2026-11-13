use super::*;
#[cfg(unix)]
use std::ffi::CString;

fn program_ctx() -> *const bn_abi::bn_ctx {
    crate::bn_abi_program_context()
}

fn bn_string(s: &str) -> *mut c_char {
    crate::string::c_string_from_bytes(s.as_bytes())
}

fn free_bn_string(ptr: *mut c_char) {
    crate::string::bn_rt_str_release(ptr);
}

#[test]
fn a_file_logger_writes_json_records_and_releases_its_handle() {
    let path = std::env::temp_dir().join(format!(
        "bn-log-abi-{}-{}.jsonl",
        std::process::id(),
        registry().next.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let path_text = bn_string(&path.to_string_lossy());
    let label = bn_string("app");
    let json = bn_string("JSON");
    let user = bn_string("ana");
    let message = bn_string("connected");
    let mut logger = 0;
    assert_eq!(
        bn_rt_log_logger_new(program_ctx(), label, json, path_text, &raw mut logger),
        BN_LOG_OK
    );
    free_bn_string(path_text);
    free_bn_string(label);
    free_bn_string(json);
    let null = std::ptr::null();
    assert_eq!(
        bn_rt_log_logger_write(
            program_ctx(),
            logger,
            2,
            message,
            null,
            null,
            null,
            user,
            null,
            0
        ),
        BN_LOG_OK
    );
    free_bn_string(user);
    free_bn_string(message);
    assert_eq!(
        bn_rt_log_logger_flush(program_ctx(), logger, 1_000),
        BN_LOG_OK
    );
    assert_eq!(
        bn_rt_log_logger_close(program_ctx(), logger, 1_000),
        BN_LOG_OK
    );
    assert_eq!(
        bn_rt_log_logger_close(program_ctx(), logger, 1_000),
        BN_LOG_OK
    );
    assert_eq!(bn_rt_log_logger_delete(program_ctx(), logger), BN_LOG_OK);
    let contents = std::fs::read_to_string(&path).unwrap();
    assert!(contents.contains("\"message\":\"connected\""));
    assert!(contents.contains("\"user\":\"ana\""));
    std::fs::remove_file(path).unwrap();
}

/// A file logger on `path`, as `Logger.New` makes it in a compiled program.
#[cfg(unix)]
fn file_logger(path: &std::path::Path) -> u64 {
    let path_text = bn_string(&path.to_string_lossy());
    let label = bn_string("app");
    let json = bn_string("JSON");
    let mut logger = 0;
    assert_eq!(
        bn_rt_log_logger_new(program_ctx(), label, json, path_text, &raw mut logger),
        BN_LOG_OK
    );
    free_bn_string(path_text);
    free_bn_string(label);
    free_bn_string(json);
    logger
}

/// One INFO record with no field.
fn info(logger: u64, message: &str) -> i32 {
    let message = bn_string(message);
    let null = std::ptr::null();
    let res = bn_rt_log_logger_write(
        program_ctx(),
        logger,
        2,
        message,
        null,
        null,
        null,
        null,
        null,
        0,
    );
    free_bn_string(message);
    res
}

#[cfg(unix)]
#[test]
fn rooted_file_transport_cannot_be_redirected_after_policy_configuration() {
    const CHILD: &str = "BN_LOG_ROOT_SWAP_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "log_abi::tests::rooted_file_transport_cannot_be_redirected_after_policy_configuration",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }

    let base = std::env::temp_dir().join(format!("bn-log-root-swap-{}", std::process::id()));
    let root = base.join("root");
    let moved = base.join("configured-root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    assert_eq!(crate::policy::bn_rt_policy_filesystem_sandboxed(), 0);
    let root_name = CString::new(root.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(
        crate::policy::bn_rt_policy_filesystem_root(1, root_name.as_ptr()),
        0
    );
    let logger = file_logger(&root.join("events.jsonl"));
    std::fs::rename(&root, &moved).unwrap();
    std::os::unix::fs::symlink(&outside, &root).unwrap();
    assert_eq!(info(logger, "safe"), BN_LOG_OK);
    assert!(moved.join("events.jsonl").is_file());
    assert!(!outside.join("events.jsonl").exists());
    std::fs::remove_file(root).unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn file_transport_reports_policy_denial_after_intermediate_symlink_swap() {
    const CHILD: &str = "BN_LOG_PARENT_SWAP_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "log_abi::tests::file_transport_reports_policy_denial_after_intermediate_symlink_swap",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }

    let base = std::env::temp_dir().join(format!("bn-log-parent-swap-{}", std::process::id()));
    let root = base.join("root");
    let live = root.join("live");
    let parked = root.join("parked");
    let outside = base.join("outside");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    assert_eq!(crate::policy::bn_rt_policy_filesystem_sandboxed(), 0);
    let root_name = CString::new(root.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(
        crate::policy::bn_rt_policy_filesystem_root(1, root_name.as_ptr()),
        0
    );
    let logger = file_logger(&live.join("events.jsonl"));
    std::fs::rename(&live, &parked).unwrap();
    std::os::unix::fs::symlink(&outside, &live).unwrap();
    assert_eq!(info(logger, "denied"), bn_core_log::codes::IO_FAILED);
    assert!(!outside.join("events.jsonl").exists());
    std::fs::remove_file(live).unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

/// A logger lives while a binding holds it: a copy retains it, each binding's
/// end releases one, and the last release destroys it.
#[test]
fn the_last_release_destroys_a_logger() {
    let label = bn_string("app");
    let json = bn_string("JSON");
    let null_dst = bn_string("NULL");
    let mut logger = 0;
    assert_eq!(
        bn_rt_log_logger_new(program_ctx(), label, json, null_dst, &raw mut logger),
        BN_LOG_OK
    );
    free_bn_string(label);
    free_bn_string(json);
    free_bn_string(null_dst);
    assert_eq!(bn_rt_log_logger_retain(program_ctx(), logger), BN_LOG_OK);
    assert_eq!(bn_rt_log_logger_delete(program_ctx(), logger), BN_LOG_OK);
    assert_eq!(info(logger, "still held"), BN_LOG_OK);
    assert_eq!(bn_rt_log_logger_delete(program_ctx(), logger), BN_LOG_OK);
    assert_eq!(
        info(logger, "destroyed"),
        bn_core_log::codes::INVALID_ARGUMENT
    );
    // Handle 0 is the error case of `Logger OR Error`: nothing to count.
    assert_eq!(bn_rt_log_logger_retain(program_ctx(), 0), BN_LOG_OK);
    assert_eq!(bn_rt_log_logger_delete(program_ctx(), 0), BN_LOG_OK);
}

/// A NUL-terminated text after 16 bytes that are no STRING header.
#[repr(C, align(8))]
struct ForeignText([u8; 32]);

/// One contract: a log field is a STRING payload; any other pointer reads as
/// empty and is never guessed to be a C string.
#[test]
fn a_log_field_that_is_not_a_string_is_refused_not_guessed() {
    let mut bytes = [0_u8; 32];
    bytes[..16].fill(0xFE);
    bytes[16..22].copy_from_slice(b"plain\0");
    let foreign = ForeignText(bytes);
    let pointer = foreign.0[16..].as_ptr().cast::<std::ffi::c_char>();
    assert_eq!(super::text(pointer), "");
}

struct Recorded {
    lines: std::sync::Mutex<Vec<Vec<u8>>>,
    refuse_file: bool,
}

extern "C" fn recorded_allows(
    _host: *mut std::ffi::c_void,
    _capability: *const std::ffi::c_char,
) -> i32 {
    bn_abi::BN_OK
}

#[allow(
    unsafe_code,
    reason = "the host context is the Recorded this test allocated"
)]
extern "C" fn recorded_console_write(
    host: *mut std::ffi::c_void,
    bytes: *const u8,
    length: i64,
) -> i32 {
    let Some(count) = usize::try_from(length).ok() else {
        return 1;
    };
    if bytes.is_null() && count > 0 {
        return 1;
    }
    // SAFETY: `host` is the Recorded pointer this test passed as host_context.
    let recorded = unsafe { &*host.cast::<Recorded>() };
    // SAFETY: `bytes` addresses `count` bytes, or the count is zero.
    let slice = unsafe { std::slice::from_raw_parts(bytes, count) };
    recorded
        .lines
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(slice.to_vec());
    bn_abi::BN_OK
}

extern "C" fn recorded_flush(_host: *mut std::ffi::c_void) -> i32 {
    bn_abi::BN_OK
}

#[allow(
    unsafe_code,
    reason = "the host context is the Recorded this test allocated"
)]
extern "C" fn recorded_file_open(
    host: *mut std::ffi::c_void,
    _path: *const std::ffi::c_char,
    file: *mut u64,
) -> i32 {
    // SAFETY: `host` is the Recorded pointer this test passed as host_context.
    let recorded = unsafe { &*host.cast::<Recorded>() };
    if recorded.refuse_file || file.is_null() {
        return 1;
    }
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(1) };
    bn_abi::BN_OK
}

extern "C" fn recorded_file_write(
    _host: *mut std::ffi::c_void,
    _file: u64,
    _bytes: *const u8,
    _length: i64,
) -> i32 {
    bn_abi::BN_OK
}

extern "C" fn recorded_file_close(_host: *mut std::ffi::c_void, _file: u64) -> i32 {
    bn_abi::BN_OK
}

extern "C" fn recorded_timestamp(_host: *mut std::ffi::c_void) -> i64 {
    0
}

extern "C" fn recorded_invoke(
    _host: *mut std::ffi::c_void,
    _callback: u64,
    _arguments: *const u64,
    _count: i64,
) -> i32 {
    1
}

fn recorded_host() -> bn_abi::bn_host_v1 {
    bn_abi::bn_host_v1::new(
        recorded_allows,
        recorded_console_write,
        recorded_flush,
        recorded_file_open,
        recorded_file_write,
        recorded_file_close,
        recorded_timestamp,
        recorded_invoke,
    )
}

/// A console write lands in the host table this call passed, and a file the
/// table refuses is `IO_FAILED` on that call's report only.
#[test]
fn a_recording_host_receives_the_line_and_a_denied_file_stays_on_its_report() {
    let host = recorded_host();
    let mut recorded = Recorded {
        lines: std::sync::Mutex::new(Vec::new()),
        refuse_file: false,
    };
    let mut report = bn_abi::bn_report::empty();
    let other = bn_abi::bn_report::empty();
    let ctx = bn_abi::bn_ctx::new(
        &raw const host,
        (&raw mut recorded).cast::<std::ffi::c_void>(),
        &raw mut report,
    );
    let label = bn_string("app");
    let json = bn_string("JSON");
    let console = bn_string("CONSOLE");
    let message = bn_string("recorded-line");
    let mut logger = 0_u64;
    assert_eq!(
        bn_rt_log_logger_new(&raw const ctx, label, json, console, &raw mut logger),
        BN_LOG_OK,
        "console logger"
    );
    free_bn_string(label);
    free_bn_string(json);
    free_bn_string(console);
    let null = std::ptr::null();
    assert_eq!(
        bn_rt_log_logger_write(
            &raw const ctx,
            logger,
            2,
            message,
            null,
            null,
            null,
            null,
            null,
            0,
        ),
        BN_LOG_OK,
        "console write"
    );
    free_bn_string(message);
    let lines = recorded
        .lines
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let owned: Vec<u8> = lines.iter().flatten().copied().collect();
    drop(lines);
    let text = String::from_utf8_lossy(&owned);
    assert!(text.contains("recorded-line"), "{text}");
    assert_eq!(
        bn_rt_log_logger_delete(&raw const ctx, logger),
        BN_LOG_OK,
        "release"
    );

    recorded.refuse_file = true;
    let path = std::env::temp_dir().join(format!("bn-log-recording-deny-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let label = bn_string("app");
    let json = bn_string("JSON");
    let destination = bn_string(&path.to_string_lossy());
    let status = bn_rt_log_logger_new(&raw const ctx, label, json, destination, &raw mut logger);
    free_bn_string(label);
    free_bn_string(json);
    free_bn_string(destination);
    let created = path.exists();
    let _ = std::fs::remove_file(&path);
    assert_eq!(status, bn_core_log::codes::IO_FAILED, "denied file");
    assert!(!created, "a refused file destination was created");
    assert_eq!(
        report.code,
        bn_core_log::codes::IO_FAILED,
        "this call's report"
    );
    assert_eq!(other.code, bn_abi::BN_OK, "the other report");
    bn_abi::bn_report_clear(&raw mut report);
}

/// A previous report must not replace this call once `adopt` runs.
fn seed_old_report(ctx: *const bn_abi::bn_ctx) {
    let operation = std::ffi::CString::new("old-op").unwrap();
    let message = std::ffi::CString::new("old-msg").unwrap();
    let cause = std::ffi::CString::new("old-cause").unwrap();
    assert_eq!(
        bn_abi::bn_report_set(
            ctx,
            bn_core_log::codes::IO_FAILED,
            operation.as_ptr(),
            message.as_ptr(),
            cause.as_ptr(),
        ),
        bn_abi::BN_OK
    );
    crate::set_error_report(
        bn_core_log::codes::CLOSED,
        "stale-op",
        "stale-msg",
        "stale-cause",
    );
}

fn adopt_new(ctx: *const bn_abi::bn_ctx) -> (i32, String, String, String) {
    crate::bn_abi_adopt_report(ctx);
    crate::take_error_report()
}

#[test]
fn an_overlong_format_does_not_adopt_an_older_report() {
    let ctx = program_ctx();
    seed_old_report(ctx);
    let format_text = "x".repeat(bn_abi::MAX_REPORT_TEXT_BYTES + 1);
    let expected = LogFailure::InvalidFormat(format_text.clone());
    let label = bn_string("app");
    let format = bn_string(&format_text);
    let destination = bn_string("CONSOLE");
    let mut logger = 0_u64;
    let status = bn_rt_log_logger_new(ctx, label, format, destination, &raw mut logger);
    free_bn_string(label);
    free_bn_string(format);
    free_bn_string(destination);
    assert_eq!(status, expected.code());
    let (code, operation, message, cause) = adopt_new(ctx);
    assert_eq!(code, expected.code());
    assert_eq!(operation, bn_core_log::Operation::New.name());
    assert_eq!(message, expected.message());
    assert_eq!(cause, expected.cause());
    assert_ne!(message, "old-msg");
}

#[test]
fn a_format_with_an_interior_nul_keeps_its_message() {
    let ctx = program_ctx();
    seed_old_report(ctx);
    let format_text = "JSO\0N";
    let expected = LogFailure::InvalidFormat(format_text.to_owned());
    let label = bn_string("app");
    let format = crate::string::c_string_from_bytes(format_text.as_bytes());
    let destination = bn_string("CONSOLE");
    let mut logger = 0_u64;
    let status = bn_rt_log_logger_new(ctx, label, format, destination, &raw mut logger);
    free_bn_string(label);
    free_bn_string(format);
    free_bn_string(destination);
    assert_eq!(status, expected.code());
    let (code, operation, message, cause) = adopt_new(ctx);
    assert_eq!(code, expected.code());
    assert_eq!(operation, bn_core_log::Operation::New.name());
    assert_eq!(message, expected.message());
    assert!(message.contains('\0'));
    assert_eq!(cause, expected.cause());
}

#[test]
fn a_c_string_stops_at_the_report_bound() {
    assert_eq!(super::c_string(std::ptr::null()), "");
    let mut kept = vec![b'G', b'E', b'T', 0];
    assert_eq!(super::c_string(kept.as_mut_ptr().cast()), "GET");
    let mut exact = vec![b'Z'; bn_abi::MAX_REPORT_TEXT_BYTES];
    exact.push(0);
    assert_eq!(
        super::c_string(exact.as_mut_ptr().cast()).len(),
        bn_abi::MAX_REPORT_TEXT_BYTES
    );
    let mut raw = vec![b'M'; bn_abi::MAX_REPORT_TEXT_BYTES + 1];
    raw.push(0);
    assert_eq!(super::c_string(raw.as_mut_ptr().cast()), "");
}

#[test]
fn log_panic_is_unavailable_on_the_call_report() {
    let source = include_str!("mod.rs");
    assert_eq!(
        source.matches("guard(ctx").count(),
        12,
        "a log export does not catch a panic"
    );
    let ctx = program_ctx();
    assert!(!ctx.is_null(), "the call has a context");
    let status = bn_rt_log_panic_probe(ctx);
    assert_eq!(
        status,
        bn_core_log::codes::UNAVAILABLE,
        "the export returns UNAVAILABLE"
    );
    // SAFETY: `program_ctx` points at this thread's slot and its report.
    let report = unsafe { (*ctx).report };
    assert!(!report.is_null(), "the call has a report");
    // SAFETY: the report belongs to that slot and stays alive for this call.
    let code = unsafe { (*report).code };
    assert_eq!(
        code,
        bn_core_log::codes::UNAVAILABLE,
        "the report records UNAVAILABLE"
    );
}
