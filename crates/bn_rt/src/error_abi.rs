// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! BN `Error` values in native builds (language/0.6/error.md). A native
//! `Error` is `{ i1 true, ptr, i64 code }`; its pointer is an error record
//! (`Message`, `Operation`, `Cause`) created here. A failing ABI call records
//! its message and cause on the thread; emitted code turns that into a record
//! (`bn_rt_error_take`) or wraps a message it already has
//! (`bn_rt_error_wrap`), and reads the fields with `bn_rt_error_field`.
//!
//! Each record is allocated with a 16-byte [`StringHeader`] immediately before
//! its address whose `len` field carries [`ERROR_RECORD_TAG`], so
//! `bn_rt_str_retain` and `bn_rt_str_release` refcount and reclaim the record
//! and its three owned field strings without a global leak set.

use std::ffi::{CStr, c_char};
use std::sync::atomic::{AtomicU64, Ordering};

use super::c_string;
use crate::string::{HEADER_SIZE, StringHeader, bn_rt_str_release};

/// Tag stored in `StringHeader::len` of a heap-allocated [`ErrorRecord`].
/// A regular `STRING` has `len <= i32::MAX as u64`, so `header_mut` rejects
/// records while `is_record` identifies them in O(1) without locking.
pub(crate) const ERROR_RECORD_TAG: u64 = (1_u64 << 63) | 0x4552_524F_5252_4543;

/// The `Error` a failed ABI call reports: code, operation, message, cause.
#[derive(Default)]
struct Report {
    code: i32,
    operation: String,
    message: String,
    cause: String,
}

thread_local! {
    /// The report of the last failed ABI call on this thread.
    static LAST_ERROR: std::cell::RefCell<Report> =
        std::cell::RefCell::new(Report::default());
}

/// Records the failure of the current ABI call with only a message (code 1);
/// the emitted code reads it back into the `Error` it builds.
pub fn set_error(message: impl Into<String>) {
    set_error_report(1, "", message, "");
}

/// Records the full `Error` of the current ABI call.
pub fn set_error_report(
    code: i32,
    operation: &str,
    message: impl Into<String>,
    cause: impl Into<String>,
) {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = Report {
            code,
            operation: operation.to_owned(),
            message: message.into(),
            cause: cause.into(),
        };
    });
}

#[must_use]
pub fn take_error_report() -> (i32, String, String, String) {
    LAST_ERROR.with(|slot| {
        let report = std::mem::take(&mut *slot.borrow_mut());
        (report.code, report.operation, report.message, report.cause)
    })
}

/// Sets the recorded report for the next `bn_rt_error_take` from C ABI. The
/// callers are external libraries, which pass plain NUL-terminated strings,
/// not STRING payloads: they are read as C strings. Reading them through
/// `text` would take the bytes before each pointer for a STRING header.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_set_report(
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) {
    set_error_report(code, c_text(operation), c_text(message), c_text(cause));
}

/// A plain NUL-terminated string; null or invalid UTF-8 is empty.
#[allow(unsafe_code)]
fn c_text<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    // SAFETY: the caller passes a non-null NUL-terminated string that lives
    // for this call (`bn_rt_error_set_report`'s contract).
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

/// One native `Error`'s fields: its code and owned NUL-terminated texts.
#[repr(C)]
struct ErrorRecord {
    code: i64,
    message: *mut c_char,
    operation: *mut c_char,
    cause: *mut c_char,
}

/// Heap block for a refcounted [`ErrorRecord`]: a 16-byte [`StringHeader`]
/// followed by the record payload (whose address is `base + HEADER_SIZE`).
#[repr(C, align(8))]
struct TaggedErrorRecord {
    header: StringHeader,
    record: ErrorRecord,
}

/// Returns the header of `pointer` when it is a live refcounted [`ErrorRecord`].
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
pub(crate) fn record_header<'a>(pointer: *const c_char) -> Option<&'a StringHeader> {
    if pointer.is_null() || !(pointer as usize).is_multiple_of(std::mem::align_of::<StringHeader>())
    {
        return None;
    }
    // SAFETY: every non-null STRING or ErrorRecord pointer is preceded by a 16-byte StringHeader.
    let header_ptr = unsafe { pointer.cast::<u8>().sub(HEADER_SIZE).cast::<StringHeader>() };
    // SAFETY: `header_ptr` is aligned and points to the header preceding `pointer`.
    let header = unsafe { &*header_ptr };
    if header.len != ERROR_RECORD_TAG {
        return None;
    }
    let rc = header.ref_count.load(Ordering::Relaxed);
    if rc == 0 || rc > crate::string::MAX_STRING_REF_COUNT {
        return None;
    }
    Some(header)
}

/// Releases the three owned `STRING` fields and frees the [`TaggedErrorRecord`]
/// once its reference count drops from 1 to 0.
#[allow(unsafe_code, clippy::cast_ptr_alignment)]
pub(crate) unsafe fn free_record(pointer: *const c_char) {
    // SAFETY: caller observed the record's reference count transition 1 -> 0.
    let record = unsafe { &*pointer.cast::<ErrorRecord>() };
    let (message, operation, cause) = (record.message, record.operation, record.cause);
    if !message.is_null() {
        bn_rt_str_release(message);
    }
    if !operation.is_null() {
        bn_rt_str_release(operation);
    }
    if !cause.is_null() {
        bn_rt_str_release(cause);
    }
    // SAFETY: `base` was allocated with `libc::malloc(size_of::<TaggedErrorRecord>())`.
    let base = unsafe { pointer.cast::<u8>().sub(HEADER_SIZE) };
    // SAFETY: `base` is the start of the `malloc` block for this record.
    unsafe { libc::free(base.cast::<libc::c_void>().cast_mut()) };
}

/// A borrowed STRING payload. Null, a pointer whose header is not a STRING's,
/// and invalid UTF-8 read as empty: the reader never guesses a C string.
fn text<'a>(ptr: *const c_char) -> &'a str {
    crate::string::slice_from_raw(ptr)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .unwrap_or("")
}

#[allow(unsafe_code, clippy::cast_ptr_alignment)]
fn new_record(code: i64, message: &str, operation: &str, cause: &str) -> *mut c_char {
    // SAFETY: allocates one `TaggedErrorRecord` block from C heap.
    let base = unsafe { libc::malloc(std::mem::size_of::<TaggedErrorRecord>()) }
        .cast::<TaggedErrorRecord>();
    if base.is_null() {
        return std::ptr::null_mut();
    }
    let tagged = TaggedErrorRecord {
        header: StringHeader {
            ref_count: AtomicU64::new(1),
            len: ERROR_RECORD_TAG,
        },
        record: ErrorRecord {
            code,
            message: c_string(message),
            operation: c_string(operation),
            cause: c_string(cause),
        },
    };
    // SAFETY: `base` is non-null and aligned to 8 from `malloc`.
    unsafe { base.write(tagged) };
    // SAFETY: `HEADER_SIZE` is the offset of `record` inside `TaggedErrorRecord`.
    unsafe { base.cast::<u8>().add(HEADER_SIZE).cast::<c_char>() }
}

/// The `Error` pointer for a HOST call: null when `failed` is 0, else a
/// record of the call's recorded report. The recorded operation wins over
/// `operation`; an unrecorded code is 1.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_take(failed: i32, operation: *const c_char) -> *mut c_char {
    if failed == 0 {
        return std::ptr::null_mut();
    }
    let report = LAST_ERROR.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    let operation = if report.operation.is_empty() {
        text(operation)
    } else {
        &report.operation
    };
    new_record(
        i64::from(report.code.max(1)),
        &report.message,
        operation,
        &report.cause,
    )
}

/// The pointer field of an alternative: `value` unchanged when `failed` is
/// false or `value` is already a record (an `Error` passed on), else a
/// record of the message `value` and `operation`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_wrap(
    failed: bool,
    value: *mut c_char,
    operation: *const c_char,
) -> *mut c_char {
    if !failed || is_record(value) {
        return value;
    }
    let msg = text(value);
    let op = text(operation);
    // The emitting call names its operation; text built-ins take their cause
    // from the shared rule (bn_core_text::builtin), as the interpreter does.
    new_record(1, msg, op, bn_core_text::builtin::failure_cause(op))
}

/// `Error.Code` of a record from `bn_rt_error_take` (1 for any other pointer).
#[allow(unsafe_code)] // C ABI: reads a record this module created.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_code(error: *const c_char) -> i64 {
    if !is_record(error) {
        return 1;
    }
    // SAFETY: a live, never-freed `ErrorRecord` from `new_record`.
    #[allow(clippy::cast_ptr_alignment)]
    let record = unsafe { &*error.cast::<ErrorRecord>() };
    record.code
}

pub(crate) fn is_record(pointer: *const c_char) -> bool {
    record_header(pointer).is_some()
}

/// Field `field` of an `Error`'s pointer: 0 `Message`, 1 `Operation`,
/// 2 `Cause`. A pointer that is not a record is a plain message (every field
/// but `Message` is empty); null is an empty `Message`.
#[allow(unsafe_code)] // C ABI: reads a record this module created.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_field(error: *const c_char, field: i32) -> *const c_char {
    if !is_record(error) {
        return if field == 0 && !error.is_null() {
            error
        } else {
            crate::string::empty_string()
        };
    }
    // SAFETY: the address is a live, never-freed `ErrorRecord` from
    // `new_record` (a `Box`, so it is aligned for `ErrorRecord`).
    #[allow(clippy::cast_ptr_alignment)]
    let record = unsafe { &*error.cast::<ErrorRecord>() };
    match field {
        0 => record.message,
        1 => record.operation,
        _ => record.cause,
    }
}

/// The code and message of an `Error` a compiled worker returned: its record
/// when `error` is one, else `fallback_code` and `error` as a plain message.
pub fn code_and_message(error: *const c_char, fallback_code: i64) -> (i64, String) {
    let code = if is_record(error) {
        bn_rt_error_code(error)
    } else {
        fallback_code
    };
    (code, text(bn_rt_error_field(error, 0)).to_owned())
}

/// `PRINT` of an `Error` with `code` and pointer `error`, in the shared text
/// (`bn_types::text::error`).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_print(code: i64, error: *const c_char) {
    use std::io::Write as _;
    let line = bn_types::text::error(
        code,
        text(bn_rt_error_field(error, 1)),
        text(bn_rt_error_field(error, 0)),
        text(bn_rt_error_field(error, 2)),
    );
    let _ = super::LibcStdout.write_all(line.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::{
        bn_rt_error_code, bn_rt_error_field, bn_rt_error_take, bn_rt_error_wrap, set_error_report,
        text,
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
        let plain = crate::c_string("column not found");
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
        let message =
            std::ffi::CString::new("destination is outside the egress policy").expect("text");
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

        let plain = crate::c_string("column not found");
        assert_eq!(bn_rt_error_wrap(false, plain, std::ptr::null()), plain);
        let wrapped = bn_rt_error_wrap(true, plain, std::ptr::null());
        assert_eq!(text(bn_rt_error_field(wrapped, 0)), "column not found");
        assert_eq!(text(bn_rt_error_field(wrapped, 2)), "");
        // Passing an `Error` on keeps its record.
        assert_eq!(bn_rt_error_wrap(true, wrapped, std::ptr::null()), wrapped);
        // A pointer from a producer that does not wrap reads as a message.
        assert_eq!(text(bn_rt_error_field(plain, 0)), "column not found");
        assert_eq!(text(bn_rt_error_field(plain, 1)), "");
        assert_eq!(text(bn_rt_error_field(std::ptr::null(), 0)), "");
        assert_eq!(crate::string::bn_rt_str_release(record), 0);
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
}
