// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! BN `Error` values in native builds (language/0.7/error.md). A native
//! `Error` is `{ i1 true, ptr, i64 code }`; its pointer is an error record
//! (`Domain`, `Message`, `Operation`, `Cause`) created here. A failing ABI call records
//! its message and cause on the thread; emitted code turns that into a record
//! (`bn_rt_error_take`) or wraps a message it already has
//! (`bn_rt_error_wrap`), and reads the fields with `bn_rt_error_field`.
//!
//! Each record is allocated with a 16-byte [`StringHeader`] immediately before
//! its address whose `len` field carries [`ERROR_RECORD_TAG`], so
//! `bn_rt_str_retain` and `bn_rt_str_release` refcount and reclaim the record
//! and its owned field strings without a global leak set.

use std::ffi::c_char;
use std::sync::atomic::AtomicU64;

use crate::string::{
    ERROR_RECORD_TAG, ErrorRecord, HEADER_SIZE, StringHeader, TaggedErrorRecord, bn_rt_str_retain,
    c_string, empty_string, live_record_header, register_error_record,
};

/// The `Error` a failed ABI call reports: code, operation, message, cause.
#[derive(Default)]
struct Report {
    domain: Option<String>,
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

/// Records the failure of the current ABI call with only a message (the
/// fallback code); the emitted code reads it back into the `Error` it builds.
pub fn set_error(message: impl Into<String>) {
    set_error_report(bn_abi::REPORT_FALLBACK_CODE, "", message, "");
}

/// Records the full `Error` of the current ABI call.
pub fn set_error_report(
    code: i32,
    operation: &str,
    message: impl Into<String>,
    cause: impl Into<String>,
) {
    set_forwarded_report("", code, operation, message, cause);
}

/// Records the full `Error` of the current ABI call, of `domain` when it is
/// not empty: an `Error` a library forwards keeps its own (`error.md`).
pub(crate) fn set_forwarded_report(
    domain: &str,
    code: i32,
    operation: &str,
    message: impl Into<String>,
    cause: impl Into<String>,
) {
    let _ = LAST_ERROR.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            *guard = Report {
                domain: (!domain.is_empty()).then(|| domain.to_owned()),
                code,
                operation: operation.to_owned(),
                message: message.into(),
                cause: cause.into(),
            };
        }
    });
}

#[must_use]
pub fn take_error_report() -> (i32, String, String, String) {
    LAST_ERROR
        .try_with(|slot| {
            slot.try_borrow_mut()
                .ok()
                .map(|mut guard| {
                    let report = std::mem::take(&mut *guard);
                    (report.code, report.operation, report.message, report.cause)
                })
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// Clears any stale report recorded on this thread before a fresh native call.
pub fn clear_error_report() {
    let _ = LAST_ERROR.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            *guard = Report::default();
        }
    });
}

/// Sets the recorded report for the next `bn_rt_error_take` from C ABI. The
/// callers are external libraries, which pass plain NUL-terminated strings,
/// not STRING payloads: they are read as bounded C strings. Reading them
/// through `text` would take the bytes before each pointer for a STRING header.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_set_report(
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) {
    let _ = std::panic::catch_unwind(|| {
        let operation = bounded_c_text(operation);
        let message = bounded_c_text(message);
        let cause = bounded_c_text(cause);
        set_error_report(code, &operation, message, cause);
    });
}

/// A plain NUL-terminated string bounded by `MAX_REPORT_TEXT_BYTES`; null,
/// unterminated, or invalid UTF-8 is empty.
#[allow(
    unsafe_code,
    reason = "reads bounded C string via bn_abi::bounded_text"
)]
fn bounded_c_text(ptr: *const c_char) -> String {
    // SAFETY: caller passes null or a NUL-terminated C string per the C ABI contract.
    unsafe { bn_abi::bounded_text(ptr) }.unwrap_or_default()
}

/// A borrowed STRING payload. Null, a pointer whose header is not a STRING's,
/// and invalid UTF-8 read as empty: the reader never guesses a C string.
fn text<'a>(ptr: *const c_char) -> &'a str {
    crate::string::slice_from_raw(ptr)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .unwrap_or("")
}

fn owned_field_text(value: &str) -> *mut c_char {
    if value.is_empty() {
        empty_string().cast_mut()
    } else {
        c_string(value)
    }
}

fn new_record(domain: &str, code: i64, message: &str, operation: &str, cause: &str) -> *mut c_char {
    allocate_record(|| ErrorRecord {
        domain: owned_field_text(domain),
        code,
        message: owned_field_text(message),
        operation: owned_field_text(operation),
        cause: owned_field_text(cause),
    })
}

#[allow(unsafe_code, clippy::cast_ptr_alignment)]
fn allocate_record(fields: impl FnOnce() -> ErrorRecord) -> *mut c_char {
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
        record: fields(),
    };
    // SAFETY: `base` is non-null and aligned to 8 from `malloc`.
    unsafe { base.write(tagged) };
    // SAFETY: `HEADER_SIZE` is the offset of `record` inside `TaggedErrorRecord`.
    let payload = unsafe { base.cast::<u8>().add(HEADER_SIZE).cast::<c_char>() };
    register_error_record(payload);
    payload
}

/// Called with four live BN STRING payloads. The returned record owns its
/// fields independently of the operand lifetimes. Null signals a failed check.
#[allow(unsafe_code, reason = "compiler runtime export for NEW Error")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_new(
    domain: *const c_char,
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) -> *mut c_char {
    crate::ffi_boundary_abi::guarded(std::ptr::null_mut(), || {
        let fields = [domain, operation, message, cause].map(text);
        if !bn_types::error_codes::valid_arguments(code, fields) {
            return std::ptr::null_mut();
        }
        // Each field owns a reference even when arguments share the same buffer.
        allocate_record(|| {
            for field in [domain, operation, message, cause] {
                bn_rt_str_retain(field);
            }
            ErrorRecord {
                domain: domain.cast_mut(),
                code: i64::from(code),
                operation: operation.cast_mut(),
                message: message.cast_mut(),
                cause: cause.cast_mut(),
            }
        })
    })
}

/// The compiler supplies the binding's canonical module after adopting the
/// report, even when a failed native call provided no report. An `Error` the
/// library forwarded keeps its own domain.
#[allow(
    unsafe_code,
    reason = "compiler runtime export for native call metadata"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_owner(status: i32, owner: *const c_char) {
    crate::ffi_boundary_abi::guarded((), || {
        if status != 0 {
            let _ = LAST_ERROR.try_with(|slot| {
                if let Ok(mut report) = slot.try_borrow_mut() {
                    report.domain.get_or_insert_with(|| text(owner).to_owned());
                }
            });
        }
    });
}

/// The `Error` pointer for a HOST call: null when `failed` is 0, else a
/// record of the call's recorded report. The recorded operation wins over
/// `operation`; the code follows [`bn_abi::error_code`].
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_take(failed: i32, operation: *const c_char) -> *mut c_char {
    std::panic::catch_unwind(|| {
        if failed == 0 {
            return std::ptr::null_mut();
        }
        let report = LAST_ERROR
            .try_with(|slot| {
                slot.try_borrow_mut()
                    .ok()
                    .map(|mut guard| std::mem::take(&mut *guard))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let operation = if report.operation.is_empty() {
            text(operation)
        } else {
            &report.operation
        };
        new_record(
            report
                .domain
                .as_deref()
                .unwrap_or_else(|| bn_types::error_codes::core_domain(operation)),
            i64::from(bn_abi::error_code(report.code)),
            &report.message,
            operation,
            &report.cause,
        )
    })
    .unwrap_or(std::ptr::null_mut())
}

/// The pointer field of an alternative: `value` unchanged when `failed` is
/// false; when `failed` is true, retains `value` if it is already an error
/// record, else allocates a fresh record of the message `value` and `operation`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_wrap(
    failed: bool,
    value: *mut c_char,
    operation: *const c_char,
) -> *mut c_char {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !failed {
            return value;
        }
        if is_record(value) {
            bn_rt_str_retain(value);
            return value;
        }
        let msg = text(value);
        let op = text(operation);
        // The emitting call names its operation; text built-ins take their cause
        // from the shared rule (bn_core_text::builtin), as the interpreter does.
        let code = if op == bn_core_text::builtin::char_operation() {
            i64::from(bn_core_text::builtin::INVALID_SCALAR)
        } else {
            i64::from(bn_abi::REPORT_FALLBACK_CODE)
        };
        new_record(
            bn_types::error_codes::core_domain(op),
            code,
            msg,
            op,
            bn_core_text::builtin::failure_cause(op),
        )
    })
}

/// `Error.Code` of a record from `bn_rt_error_take` (1 for any other pointer).
#[allow(unsafe_code)] // C ABI: reads a record this module created.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_code(error: *const c_char) -> i64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        if !is_record(error) {
            return 1;
        }
        // SAFETY: `is_record` confirmed a live `TaggedErrorRecord` from `new_record`.
        #[allow(clippy::cast_ptr_alignment)]
        let record = unsafe { &*error.cast::<ErrorRecord>() };
        record.code
    })
}

pub(crate) fn is_record(pointer: *const c_char) -> bool {
    live_record_header(pointer).is_some()
}

/// Field `field` of an `Error`'s pointer: 0 `Message`, 1 `Operation`,
/// 2 `Cause`, 3 `Domain`. A pointer that is not a record is a plain message (every field
/// but `Message` is empty); null is an empty `Message`.
#[allow(unsafe_code)] // C ABI: reads a record this module created.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_field(error: *const c_char, field: i32) -> *const c_char {
    crate::ffi_boundary_abi::guarded_or_end(|| {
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
            3 => record.domain,
            _ => record.cause,
        }
    })
}

/// The code and message of an `Error` a compiled worker returned: its record
/// when `error` is one, else `fallback_code` and `error` as a plain message.
pub fn code_and_message(error: *const c_char, fallback_code: i64) -> (i64, String) {
    let code = if is_record(error) {
        bn_rt_error_code(error)
    } else {
        fallback_code
    };
    let message = bn_abi::report_prefix(text(bn_rt_error_field(error, 0)));
    (code, message.to_owned())
}

/// `PRINT` of an `Error` with `code` and pointer `error`, in the shared text
/// (`bn_types::text::error`).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_error_print(code: i64, error: *const c_char) {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        use std::io::Write as _;
        let _ = super::LibcStdout.write_all(error_text(code, error).as_bytes());
    });
}

fn error_text(code: i64, error: *const c_char) -> String {
    bn_types::text::error(
        code,
        text(bn_rt_error_field(error, 1)),
        text(bn_rt_error_field(error, 0)),
        text(bn_rt_error_field(error, 2)),
    )
}

/// Records `START_ERROR` for an `Error` with `code` and pointer `error` that
/// `Start` returned; the `Start` site prints it
/// (`bn_rt_trap_report_failure`), as `bni` stops there.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_start_error(code: i64, error: *const c_char) {
    crate::ffi_boundary_abi::guarded((), || {
        crate::trap_abi::record_failure(crate::RuntimeFailure {
            code: bn_catalog::text("entry", "start.error_code"),
            facts: vec![("detail", error_text(code, error))],
        });
    });
}

#[cfg(test)]
#[path = "error_abi_tests.rs"]
mod tests;
