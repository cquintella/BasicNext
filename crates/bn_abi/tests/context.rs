// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The context, the host table and the call-scoped report.

#![allow(
    unsafe_code,
    reason = "the test builds a C host table and reads the report strings it stored"
)]

use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of};

use bn_abi::{
    ABI_VERSION, BN_NULL_ARGUMENT, BN_OK, BN_STOP, BN_TEXT_UNTERMINATED, BnLibraryDestructor,
    MAX_REPORT_TEXT_BYTES, bn_ctx, bn_host_v1, bn_report, report_stop,
};
use bn_rt::{bn_abi_verify_layout, bn_report_clear, bn_report_set};

struct Recorder {
    written: Vec<u8>,
}

extern "C" fn allows(_host: *mut c_void, _capability: *const c_char) -> i32 {
    BN_OK
}

extern "C" fn console_write(host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    let recorder_ptr = host.cast::<Recorder>();
    // SAFETY: this test stores `&mut Recorder` in `host_context`.
    let recorder = unsafe { &mut *recorder_ptr };
    let Ok(count) = usize::try_from(length) else {
        return BN_NULL_ARGUMENT;
    };
    // SAFETY: `bytes` addresses `count` bytes passed by this test.
    let slice = unsafe { std::slice::from_raw_parts(bytes, count) };
    recorder.written.extend_from_slice(slice);
    BN_OK
}

extern "C" fn console_flush(_host: *mut c_void) -> i32 {
    BN_OK
}

extern "C" fn file_open_append(_host: *mut c_void, _path: *const c_char, _file: *mut u64) -> i32 {
    BN_OK
}

extern "C" fn file_write(_host: *mut c_void, _file: u64, _bytes: *const u8, _length: i64) -> i32 {
    BN_OK
}

extern "C" fn file_close(_host: *mut c_void, _file: u64) -> i32 {
    BN_OK
}

extern "C" fn timestamp_ms(_host: *mut c_void) -> i64 {
    0
}

extern "C" fn invoke(
    _host: *mut c_void,
    _callback: u64,
    _arguments: *const u64,
    _count: i64,
) -> i32 {
    BN_OK
}

extern "C" fn arc_register(
    _host: *mut c_void,
    _class: *const c_char,
    _payload: *mut c_void,
    _destructor: Option<BnLibraryDestructor>,
) -> u64 {
    0
}

extern "C" fn arc_resolve(_host: *mut c_void, _handle: u64, _class: *const c_char) -> *mut c_void {
    std::ptr::null_mut()
}

extern "C" fn arc_retain(_host: *mut c_void, _handle: u64) -> i32 {
    BN_OK
}

extern "C" fn arc_release(_host: *mut c_void, _handle: u64) -> i32 {
    BN_OK
}

extern "C" fn string_bytes(
    _host: *mut c_void,
    _text: *const c_char,
    _out_bytes: *mut *const u8,
    _out_len: *mut u64,
) -> i32 {
    BN_OK
}

extern "C" fn string_new(
    _host: *mut c_void,
    _bytes: *const u8,
    _length: i64,
    _out: *mut *mut c_char,
) -> i32 {
    BN_OK
}

extern "C" fn string_release(_host: *mut c_void, _text: *mut c_char) -> i32 {
    BN_OK
}

extern "C" fn file_open(
    _host: *mut c_void,
    _path: *const c_char,
    _mode: i32,
    _file: *mut u64,
) -> i32 {
    BN_OK
}

extern "C" fn file_read(
    _host: *mut c_void,
    _file: u64,
    _buffer: *mut u8,
    _length: i64,
    _out_read: *mut i64,
) -> i32 {
    BN_OK
}

extern "C" fn file_create_private(
    _host: *mut c_void,
    _path: *const c_char,
    _out_file: *mut u64,
) -> i32 {
    BN_OK
}

extern "C" fn file_discard(_host: *mut c_void, _file: u64) -> i32 {
    BN_OK
}

extern "C" fn path_authorize(_host: *mut c_void, _path: *const c_char, _write: i32) -> i32 {
    BN_OK
}

extern "C" fn file_seek(
    _host: *mut c_void,
    _file: u64,
    _offset: i64,
    _whence: i32,
    _out_pos: *mut u64,
) -> i32 {
    BN_OK
}

extern "C" fn dir_create_all(_host: *mut c_void, _path: *const c_char) -> i32 {
    BN_OK
}

extern "C" fn file_create_staged(
    _host: *mut c_void,
    _path: *const c_char,
    _replace: i32,
    _out_file: *mut u64,
) -> i32 {
    BN_OK
}

extern "C" fn ffi_path(_host: *mut c_void, _index: u32, _out: *mut *mut c_char) -> i32 {
    BN_OK
}

extern "C" fn copy_at_end(
    _host: *mut c_void,
    _action: Option<bn_abi::BnCopyEndAction>,
    _data: u64,
) -> i32 {
    BN_OK
}

extern "C" fn program_directory(_host: *mut c_void, _out: *mut *mut c_char) -> i32 {
    BN_OK
}

extern "C" fn socket_place(_host: *mut c_void) -> i32 {
    BN_OK
}

fn host_table() -> bn_host_v1 {
    extern "C" fn no_region(_host: *mut c_void, _parameter: u32) -> u64 {
        0
    }
    bn_host_v1::new(
        allows,
        console_write,
        console_flush,
        file_open_append,
        file_write,
        file_close,
        timestamp_ms,
        invoke,
        arc_register,
        arc_resolve,
        arc_retain,
        arc_release,
        string_bytes,
        string_new,
        string_release,
        file_open,
        file_read,
        file_create_private,
        file_discard,
        path_authorize,
        file_seek,
        dir_create_all,
        file_create_staged,
        ffi_path,
        copy_at_end,
        program_directory,
        socket_place,
        socket_place,
        no_region,
    )
}

fn ctx_for(host: &bn_host_v1, report: &mut bn_report) -> bn_ctx {
    bn_ctx::new(
        std::ptr::from_ref(host),
        std::ptr::null_mut(),
        std::ptr::from_mut(report),
    )
}

fn c_text(text: *const c_char) -> String {
    assert!(!text.is_null(), "a stored report string is non-null");
    let text_bytes = text.cast::<u8>();
    let mut bytes = Vec::new();
    let mut ended = false;
    for index in 0..=MAX_REPORT_TEXT_BYTES {
        // SAFETY: `index` stays inside the copy `bn_report_set` stored.
        let at = unsafe { text_bytes.add(index) };
        // SAFETY: one byte of that copy.
        let byte = unsafe { at.read() };
        if byte == 0 {
            ended = true;
            break;
        }
        assert!(
            index < MAX_REPORT_TEXT_BYTES,
            "a stored report string ends within the bound"
        );
        bytes.push(byte);
    }
    assert!(ended, "a stored report string ends within the bound");
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn context_and_host_match_the_c_record() {
    assert_eq!(ABI_VERSION, 0, "version 0 is the record this crate serves");
    let host = host_table();
    let mut report = bn_report::empty();
    let ctx = ctx_for(&host, &mut report);
    assert_eq!(ctx.abi_version, ABI_VERSION, "the context states version 0");
    assert_eq!(
        ctx.size,
        u32::try_from(size_of::<bn_ctx>()).unwrap_or(u32::MAX),
        "the context size is this struct"
    );
    assert_eq!(
        host.abi_version, ABI_VERSION,
        "the host table states version 0"
    );
    assert_eq!(
        host.size,
        u32::try_from(size_of::<bn_host_v1>()).unwrap_or(u32::MAX),
        "the host table size is this struct"
    );
    assert!(ctx.copy.is_null(), "no module copy is installed");
    assert!(
        report.operation.is_null(),
        "an empty report has no operation"
    );
    assert!(report.message.is_null(), "an empty report has no message");
    assert!(report.cause.is_null(), "an empty report has no cause");
}

#[test]
fn c_records_keep_declaration_order() {
    assert_eq!(
        offset_of!(bn_ctx, abi_version),
        0,
        "version is the first field"
    );
    assert!(
        offset_of!(bn_ctx, abi_version) < offset_of!(bn_ctx, size),
        "bn_ctx fields follow the C record"
    );
    assert!(
        offset_of!(bn_ctx, size) < offset_of!(bn_ctx, host),
        "bn_ctx fields follow the C record"
    );
    assert!(
        offset_of!(bn_ctx, host) < offset_of!(bn_ctx, host_context),
        "bn_ctx fields follow the C record"
    );
    assert!(
        offset_of!(bn_ctx, host_context) < offset_of!(bn_ctx, copy),
        "bn_ctx fields follow the C record"
    );
    assert!(
        offset_of!(bn_ctx, copy) < offset_of!(bn_ctx, report),
        "bn_ctx fields follow the C record"
    );
    assert_eq!(
        offset_of!(bn_host_v1, abi_version),
        0,
        "version is the first field"
    );
    assert!(
        offset_of!(bn_host_v1, abi_version) < offset_of!(bn_host_v1, size),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, size) < offset_of!(bn_host_v1, allows),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, allows) < offset_of!(bn_host_v1, console_write),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, console_write) < offset_of!(bn_host_v1, console_flush),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, console_flush) < offset_of!(bn_host_v1, file_open_append),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, file_open_append) < offset_of!(bn_host_v1, file_write),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, file_write) < offset_of!(bn_host_v1, file_close),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, file_close) < offset_of!(bn_host_v1, timestamp_ms),
        "bn_host_v1 fields follow the C record"
    );
    assert!(
        offset_of!(bn_host_v1, timestamp_ms) < offset_of!(bn_host_v1, invoke),
        "bn_host_v1 fields follow the C record"
    );
    assert_eq!(offset_of!(bn_report, code), 0, "code is the first field");
    assert!(
        offset_of!(bn_report, code) < offset_of!(bn_report, operation),
        "bn_report fields follow the C record"
    );
    assert!(
        offset_of!(bn_report, operation) < offset_of!(bn_report, message),
        "bn_report fields follow the C record"
    );
    assert!(
        offset_of!(bn_report, message) < offset_of!(bn_report, cause),
        "bn_report fields follow the C record"
    );
}

#[test]
fn a_recording_host_is_reached_through_the_context() {
    let host = host_table();
    let mut recorder = Recorder {
        written: Vec::new(),
    };
    let mut report = bn_report::empty();
    let ctx = bn_ctx::new(
        std::ptr::from_ref(&host),
        std::ptr::from_mut(&mut recorder).cast::<c_void>(),
        std::ptr::from_mut(&mut report),
    );
    let bytes = b"line";
    // SAFETY: `ctx.host` points at `host`, which outlives this call.
    let write = unsafe { (*ctx.host).console_write };
    let length = i64::try_from(bytes.len()).unwrap_or(0);
    let status = write(ctx.host_context, bytes.as_ptr(), length);
    assert_eq!(status, BN_OK, "the recording write succeeds");
    assert_eq!(
        recorder.written, b"line",
        "the bytes land in the host table"
    );
}

#[test]
fn a_nested_report_does_not_overwrite_the_outer_one() {
    let host = host_table();
    let mut outer = bn_report::empty();
    let mut inner = bn_report::empty();
    let outer_ctx = ctx_for(&host, &mut outer);
    let inner_ctx = ctx_for(&host, &mut inner);
    let status = bn_report_set(
        std::ptr::from_ref(&outer_ctx),
        1,
        c"outer".as_ptr(),
        c"outer-message".as_ptr(),
        c"outer-cause".as_ptr(),
    );
    assert_eq!(status, BN_OK, "the outer report is recorded");
    let status = bn_report_set(
        std::ptr::from_ref(&inner_ctx),
        2,
        c"inner".as_ptr(),
        c"inner-message".as_ptr(),
        c"inner-cause".as_ptr(),
    );
    assert_eq!(status, BN_OK, "the inner report is recorded");
    assert_eq!(outer.code, 1, "the outer code stays");
    assert_eq!(c_text(outer.operation), "outer");
    assert_eq!(c_text(outer.message), "outer-message");
    assert_eq!(c_text(outer.cause), "outer-cause");
    assert_eq!(inner.code, 2, "the inner code is its own");
    assert_eq!(c_text(inner.operation), "inner");
    assert_eq!(c_text(inner.message), "inner-message");
    assert_eq!(c_text(inner.cause), "inner-cause");
    // SAFETY: `outer` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut outer)) };
    // SAFETY: `outer` is still valid; a second clear is a documented no-op.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut outer)) };
    assert_eq!(outer.code, BN_OK, "a cleared report has no failure");
    assert!(outer.operation.is_null(), "clear drops the operation");
    assert!(outer.message.is_null(), "clear drops the message");
    assert!(outer.cause.is_null(), "clear drops the cause");
    assert_eq!(
        c_text(inner.operation),
        "inner",
        "clearing the outer leaves the inner"
    );
    // SAFETY: `inner` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut inner)) };
}

#[test]
fn the_library_keeps_no_pointer_after_the_call() {
    let host = host_table();
    let mut report = bn_report::empty();
    let ctx = ctx_for(&host, &mut report);
    let mut operation = Vec::from(&b"keep"[..]);
    operation.push(0);
    let status = bn_report_set(
        std::ptr::from_ref(&ctx),
        3,
        operation.as_ptr().cast::<c_char>(),
        std::ptr::null(),
        std::ptr::null(),
    );
    assert_eq!(status, BN_OK, "null texts are empty strings");
    operation[..4].copy_from_slice(b"XXXX");
    assert_eq!(report.code, 3, "the code is the one passed");
    assert_eq!(
        c_text(report.operation),
        "keep",
        "the copy outlives the source"
    );
    assert_eq!(c_text(report.message), "", "a null message is empty");
    assert_eq!(c_text(report.cause), "", "a null cause is empty");
    // SAFETY: `report` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut report)) };
}

#[test]
fn a_null_context_or_report_is_refused() {
    let status = bn_report_set(
        std::ptr::null(),
        1,
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
    );
    assert_eq!(status, BN_NULL_ARGUMENT, "a null context writes nothing");
    let host = host_table();
    let ctx = bn_ctx::new(
        std::ptr::from_ref(&host),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    let status = bn_report_set(
        std::ptr::from_ref(&ctx),
        1,
        c"nope".as_ptr(),
        c"nope".as_ptr(),
        c"nope".as_ptr(),
    );
    assert_eq!(status, BN_NULL_ARGUMENT, "a null report writes nothing");
}

#[test]
fn unterminated_text_is_refused_and_writes_nothing() {
    let host = host_table();
    let mut report = bn_report::empty();
    report.code = 4;
    let ctx = ctx_for(&host, &mut report);
    let unterminated = vec![b'a'; MAX_REPORT_TEXT_BYTES + 1];
    let status = bn_report_set(
        std::ptr::from_ref(&ctx),
        5,
        c"op".as_ptr(),
        unterminated.as_ptr().cast::<c_char>(),
        c"cause".as_ptr(),
    );
    assert_eq!(
        status, BN_TEXT_UNTERMINATED,
        "no terminator inside the bound"
    );
    assert_eq!(report.code, 4, "a refused call leaves the report");
    assert!(
        report.operation.is_null(),
        "a refused call writes no operation"
    );
    assert!(report.message.is_null(), "a refused call writes no message");
    assert!(report.cause.is_null(), "a refused call writes no cause");
}

#[test]
fn a_text_at_the_bound_is_copied() {
    let host = host_table();
    let mut report = bn_report::empty();
    let ctx = ctx_for(&host, &mut report);
    let mut text = vec![b'b'; MAX_REPORT_TEXT_BYTES];
    text.push(0);
    let status = bn_report_set(
        std::ptr::from_ref(&ctx),
        6,
        text.as_ptr().cast::<c_char>(),
        text.as_ptr().cast::<c_char>(),
        text.as_ptr().cast::<c_char>(),
    );
    assert_eq!(
        status, BN_OK,
        "the bound includes a full text plus its terminator"
    );
    assert_eq!(
        c_text(report.operation).len(),
        MAX_REPORT_TEXT_BYTES,
        "the copy keeps every byte up to the bound"
    );
    assert!(
        c_text(report.operation).chars().all(|byte| byte == 'b'),
        "the copy is the bytes that were passed"
    );
    // SAFETY: `report` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut report)) };
}

#[test]
fn replacing_a_report_drops_the_previous_text() {
    let host = host_table();
    let mut report = bn_report::empty();
    let ctx = ctx_for(&host, &mut report);
    let first = bn_report_set(
        std::ptr::from_ref(&ctx),
        1,
        c"first".as_ptr(),
        c"first".as_ptr(),
        c"first".as_ptr(),
    );
    assert_eq!(first, BN_OK, "the first text is recorded");
    let second = bn_report_set(
        std::ptr::from_ref(&ctx),
        8,
        c"second".as_ptr(),
        c"second".as_ptr(),
        c"second".as_ptr(),
    );
    assert_eq!(second, BN_OK, "the second text is recorded");
    assert_eq!(report.code, 8, "the later code replaces the earlier one");
    assert_eq!(
        c_text(report.operation),
        "second",
        "the later text replaces the earlier one"
    );
    // SAFETY: `report` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut report)) };
}

#[test]
fn a_stop_names_its_diagnostic_on_the_report_and_returns_the_stop_status() {
    let host = host_table();
    let mut report = bn_report::empty();
    let ctx = ctx_for(&host, &mut report);
    let status = report_stop(std::ptr::from_ref(&ctx), "NUMERIC_OVERFLOW");
    assert_eq!(status, BN_STOP, "the export returns the stop status");
    assert_eq!(report.code, BN_STOP, "the report records the stop");
    assert_eq!(c_text(report.message), "NUMERIC_OVERFLOW");
    assert_eq!(c_text(report.operation), "");
    assert_eq!(c_text(report.cause), "");
    assert_ne!(BN_STOP, BN_OK, "a stop is never success");
    // SAFETY: `report` is a valid stack-allocated `bn_report` owned by this test.
    unsafe { bn_report_clear(std::ptr::from_mut(&mut report)) };
}

#[test]
fn a_stop_without_a_context_records_nothing_and_still_stops() {
    assert_eq!(report_stop(std::ptr::null(), "NUMERIC_OVERFLOW"), BN_STOP);
}

#[test]
fn host_table_slot_validation_checks_abi_and_readable_size() {
    let slot_end = offset_of!(bn_host_v1, string_new) + size_of::<bn_abi::BnStringNew>();
    assert!(
        bn_abi::host_table_has_slot(
            ABI_VERSION,
            u32::try_from(size_of::<bn_host_v1>()).unwrap_or(u32::MAX),
            slot_end
        ),
        "full v0 table must expose string_new"
    );
    assert!(
        !bn_abi::host_table_has_slot(
            ABI_VERSION,
            u32::try_from(slot_end - 1).unwrap_or(0),
            slot_end
        ),
        "table one byte too short must refuse string_new"
    );
    assert!(
        !bn_abi::host_table_has_slot(
            ABI_VERSION + 1,
            u32::try_from(size_of::<bn_host_v1>()).unwrap_or(u32::MAX),
            slot_end
        ),
        "unsupported ABI version must refuse string_new"
    );
    assert!(
        offset_of!(bn_host_v1, arc_release) < offset_of!(bn_host_v1, string_bytes)
            && offset_of!(bn_host_v1, string_bytes) < offset_of!(bn_host_v1, string_new)
            && offset_of!(bn_host_v1, string_new) < offset_of!(bn_host_v1, string_release)
            && offset_of!(bn_host_v1, string_release) < offset_of!(bn_host_v1, file_open)
            && offset_of!(bn_host_v1, file_open) < offset_of!(bn_host_v1, file_read)
            && offset_of!(bn_host_v1, file_read) < offset_of!(bn_host_v1, file_create_private)
            && offset_of!(bn_host_v1, file_create_private) < offset_of!(bn_host_v1, file_discard)
            && offset_of!(bn_host_v1, file_discard) < offset_of!(bn_host_v1, path_authorize),
        "STRING and file slots are appended in order after arc_release"
    );
    // Unaligned c_values pointer is rejected even when count == 0.
    assert_eq!(
        bn_abi_verify_layout(std::ptr::null(), std::ptr::without_provenance::<u32>(1), 0),
        bn_abi::BN_NULL_ARGUMENT
    );
}
