use super::{
    bn_rt_error_code, bn_rt_error_field, bn_rt_error_take, bn_rt_error_wrap, set_error_report, text,
};

/// A NUL-terminated text after 16 bytes that are no STRING header (a
/// reference count above the heap ceiling that is not the immortal one).
#[repr(C, align(8))]
struct ForeignText([u8; 32]);

fn foreign_text(body: &[u8]) -> ForeignText {
    let mut bytes = [0_u8; 32];
    bytes[..16].fill(0xFE);
    bytes[16..16 + body.len()].copy_from_slice(body);
    ForeignText(bytes)
}

/// One contract per reader: a pointer that is not a STRING payload is
/// refused (read as empty), never guessed to be a C string.
#[test]
fn a_c_string_is_refused_not_guessed() {
    let foreign = foreign_text(b"plain\0");
    let pointer = foreign.0[16..].as_ptr().cast::<std::ffi::c_char>();
    assert_eq!(text(pointer), "");
}

/// The empty fields of a plain message are STRING payloads: emitted code
/// reads their header like any other STRING.
#[test]
fn the_empty_fields_of_a_plain_message_are_strings() {
    let plain = crate::string::c_string("column not found");
    for field in [1, 2] {
        let pointer = bn_rt_error_field(plain, field);
        assert_eq!(crate::string::slice_from_raw(pointer), Some(&b""[..]));
    }
    assert_eq!(
        crate::string::slice_from_raw(bn_rt_error_field(std::ptr::null(), 0)),
        Some(&b""[..])
    );
    assert_eq!(crate::string::bn_rt_str_release(plain), 0);
}

/// A library reports its failure with plain NUL-terminated strings, not
/// STRING payloads: the record keeps their text.
#[test]
fn a_report_of_plain_c_strings_keeps_its_texts() {
    let operation = std::ffi::CString::new("SampleLib.Client.Request").expect("text");
    let message = std::ffi::CString::new("destination is outside the egress policy").expect("text");
    let cause = std::ffi::CString::new("a private address").expect("text");
    super::bn_rt_error_set_report(7, operation.as_ptr(), message.as_ptr(), cause.as_ptr());
    let record = bn_rt_error_take(1, std::ptr::null());
    assert_eq!(bn_rt_error_code(record), 7);
    assert_eq!(
        text(bn_rt_error_field(record, 0)),
        "destination is outside the egress policy"
    );
    assert_eq!(
        text(bn_rt_error_field(record, 1)),
        "SampleLib.Client.Request"
    );
    assert_eq!(text(bn_rt_error_field(record, 2)), "a private address");
    assert_eq!(crate::string::bn_rt_str_release(record), 0);
}

#[test]
fn records_carry_three_fields_and_plain_messages_still_read() {
    assert!(bn_rt_error_take(0, c"HOST.X".as_ptr()).is_null());
    set_error_report(2, "HOST.FileSystem.Open", "cannot open", "not found");
    let record = bn_rt_error_take(1, std::ptr::null());
    assert_eq!(bn_rt_error_code(record), 2);
    assert_eq!(text(bn_rt_error_field(record, 0)), "cannot open");
    assert_eq!(text(bn_rt_error_field(record, 1)), "HOST.FileSystem.Open");
    assert_eq!(text(bn_rt_error_field(record, 2)), "not found");

    let plain = crate::string::c_string("column not found");
    assert_eq!(bn_rt_error_wrap(false, plain, std::ptr::null()), plain);
    let wrapped = bn_rt_error_wrap(true, plain, std::ptr::null());
    assert_eq!(text(bn_rt_error_field(wrapped, 0)), "column not found");
    assert_eq!(text(bn_rt_error_field(wrapped, 2)), "");
    // Passing an `Error` on keeps its record and retains an owned reference.
    let rewrapped = bn_rt_error_wrap(true, wrapped, std::ptr::null());
    assert_eq!(rewrapped, wrapped);
    // A pointer from a producer that does not wrap reads as a message.
    assert_eq!(text(bn_rt_error_field(plain, 0)), "column not found");
    assert_eq!(text(bn_rt_error_field(plain, 1)), "");
    assert_eq!(text(bn_rt_error_field(std::ptr::null(), 0)), "");
    assert_eq!(crate::string::bn_rt_str_release(record), 0);
    assert_eq!(crate::string::bn_rt_str_release(rewrapped), 0);
    assert_eq!(crate::string::bn_rt_str_release(wrapped), 0);
    assert_eq!(crate::string::bn_rt_str_release(plain), 0);
}

#[test]
fn error_records_participate_in_refcounted_retain_and_release_without_leaking() {
    const CHILD: &str = "BN_ERROR_RECORD_LIVE_COUNT_CHILD";
    const NAME: &str = "error_abi::tests::error_records_participate_in_refcounted_retain_and_release_without_leaking";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", NAME])
            .env(CHILD, "1")
            .output()
            .expect("spawn error_abi test child");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let before = crate::string::live_string_count();
    for _ in 0..1_000 {
        let shared = crate::string::c_string("módulo\0field");
        let constructed = super::bn_rt_error_new(shared, 7, shared, shared, shared);
        assert!(!constructed.is_null());
        assert_eq!(bn_rt_error_field(constructed, 3), shared.cast_const());
        assert_eq!(crate::string::bn_rt_str_release(shared), 0);
        for index in 0..=3 {
            assert_eq!(text(bn_rt_error_field(constructed, index)), "módulo\0field");
        }
        assert_eq!(crate::string::bn_rt_str_release(constructed), 0);
        set_error_report(5, "HOST.FileSystem.Open", "cannot open file", "not found");
        let record = bn_rt_error_take(1, std::ptr::null());
        assert!(!record.is_null());
        assert_eq!(bn_rt_error_code(record), 5);
        assert_eq!(crate::string::bn_rt_str_retain(record), 0);
        assert_eq!(crate::string::bn_rt_str_release(record), 0);
        assert_eq!(text(bn_rt_error_field(record, 0)), "cannot open file");
        assert_eq!(crate::string::bn_rt_str_release(record), 0);
    }
    assert_eq!(crate::string::live_string_count(), before);
}

#[test]
fn error_record_arc_wrap_retains_existing_record() {
    const CHILD: &str = "BN_ERROR_RECORD_WRAP_RETAIN_CHILD";
    const NAME: &str = "error_abi::tests::error_record_arc_wrap_retains_existing_record";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", NAME])
            .env(CHILD, "1")
            .output()
            .expect("spawn error_abi wrap child");
        assert!(
            result.status.success(),
            "status={:?}\nstderr={}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let before = crate::string::live_string_count();
    set_error_report(9, "HOST.FileSystem.Open", "wrapped message", "missing");
    let original = bn_rt_error_take(1, std::ptr::null());
    assert!(!original.is_null());
    let wrapped = bn_rt_error_wrap(true, original, std::ptr::null());
    assert_eq!(wrapped, original);
    // Releasing the original must leave the wrapped copy alive and readable.
    assert_eq!(crate::string::bn_rt_str_release(original), 0);
    assert_eq!(bn_rt_error_code(wrapped), 9);
    assert_eq!(text(bn_rt_error_field(wrapped, 0)), "wrapped message");
    assert_eq!(crate::string::bn_rt_str_release(wrapped), 0);
    assert_eq!(crate::string::live_string_count(), before);
}

#[test]
fn error_record_arc_double_release_traps() {
    const CHILD: &str = "BN_ERROR_RECORD_DOUBLE_RELEASE_CHILD";
    const NAME: &str = "error_abi::tests::error_record_arc_double_release_traps";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", NAME])
            .env(CHILD, "1")
            .output()
            .expect("spawn error_abi double-release child");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success(),
            "double release of an error record must trap instead of succeeding silently; stderr={stderr}"
        );
        let expected = bn_catalog::text("string", "release-of-zero");
        assert!(
            stderr.contains(expected),
            "expected '{expected}' in stderr, got: {stderr}"
        );
        return;
    }
    set_error_report(3, "Op", "boom", "cause");
    let record = bn_rt_error_take(1, std::ptr::null());
    assert!(!record.is_null());
    assert_eq!(crate::string::bn_rt_str_release(record), 0);
    let _ = crate::string::bn_rt_str_release(record);
}

#[test]
fn c_abi_hostile_null_and_stale_inputs_fail_closed() {
    const CHILD: &str = "BN_RT_C_ABI_HOSTILE_CHILD";
    const NAME: &str = "error_abi::tests::c_abi_hostile_null_and_stale_inputs_fail_closed";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", NAME])
            .env(CHILD, "1")
            .output()
            .expect("spawn hostile C ABI child");
        assert!(
            result.status.success(),
            "status={:?}\nstdout={}\nstderr={}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }

    // String retain/release on NULL and small aligned non-null pointers are safe no-ops (0).
    assert_eq!(crate::string::bn_rt_str_retain(std::ptr::null()), 0);
    assert_eq!(crate::string::bn_rt_str_release(std::ptr::null()), 0);
    let small_aligned = std::ptr::without_provenance::<std::ffi::c_char>(8);
    assert_eq!(crate::string::bn_rt_str_retain(small_aligned), 0);
    assert_eq!(crate::string::bn_rt_str_release(small_aligned), 0);

    // Error ABI on NULL and out-of-range field indices fail closed without UB.
    assert_eq!(bn_rt_error_code(std::ptr::null()), 1);
    for field in [0, 1, 2, 3, 99] {
        assert_eq!(text(bn_rt_error_field(std::ptr::null(), field)), "");
    }
    assert!(bn_rt_error_wrap(false, std::ptr::null_mut(), std::ptr::null()).is_null());
    let wrapped_null = bn_rt_error_wrap(true, std::ptr::null_mut(), std::ptr::null());
    assert!(!wrapped_null.is_null());
    assert_eq!(crate::string::bn_rt_str_release(wrapped_null), 0);

    // ARC C ABI on zero and destroyed (stale) object ids fails closed (-1 / null).
    assert_eq!(crate::arc_abi::bn_rt_arc_retain(0, 0, 0), -1);
    assert_eq!(crate::arc_abi::bn_rt_arc_release(0, 0, 0), -1);
    assert!(crate::arc_abi::bn_rt_arc_address(0).is_null());
    let class_name = c"HostileBox";
    let mut dummy = 0_u64;
    let id = crate::arc_abi::bn_rt_arc_register(
        class_name.as_ptr(),
        std::ptr::from_mut(&mut dummy).cast(),
        1,
        1,
    );
    assert_ne!(id, 0);
    assert_eq!(crate::arc_abi::bn_rt_arc_release(id, 2, 1), 1);
    assert_eq!(crate::arc_abi::bn_rt_arc_finish_destroy(id), 0);
    assert!(crate::arc_abi::bn_rt_arc_address(id).is_null());
    assert_eq!(crate::arc_abi::bn_rt_arc_retain(id, 3, 1), -1);
    assert_eq!(crate::arc_abi::bn_rt_arc_release(id, 4, 1), -1);

    // File C ABI on NULL outputs/paths and invalid handles returns non-zero status.
    assert_ne!(crate::file_abi::bn_rt_file_new(std::ptr::null_mut()), 0);
    assert_ne!(
        crate::file_abi::bn_rt_file_open(std::ptr::null(), 0, std::ptr::null_mut()),
        0
    );
    assert_ne!(crate::file_abi::bn_rt_file_retain(0), 0);
    assert_ne!(crate::file_abi::bn_rt_file_release(0), 0);
    assert_ne!(crate::file_abi::bn_rt_file_close(0), 0);
    assert_ne!(crate::file_abi::bn_rt_file_write(0, std::ptr::null()), 0);
    assert_ne!(
        crate::file_abi::bn_rt_file_read_all(0, std::ptr::null_mut()),
        0
    );
}
