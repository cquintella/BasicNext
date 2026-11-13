// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Generated thunks for `BNLog`: one per native and handle record, context
//! first, a struct as one pointer, and STRING / handle results that return
//! the live string count to its start. A failure leaves its report on the
//! context of that call.

use std::ffi::c_char;
use std::fs;
use std::path::Path;

use bn_abi::thunk::{Argument, Entry, Failure, FieldKind, ResultShape, Value, Word};
use bn_abi::{bn_ctx, bn_report};
use bn_ir::binding::{AbiType, BindingTable, MemberBinding, Receiver, ResultConvention};
use bn_rt::string::{bn_rt_str_release, c_string_from_bytes, empty_string, live_string_count};

const FAILURE_CODE: i32 = 1;
const MADE_HANDLE: u64 = 42;
const FAIL_TEXT: &str = "fail";

#[allow(clippy::panic, reason = "a missing value fails the test")]
fn required<T>(value: Option<T>, what: &str) -> T {
    value.unwrap_or_else(|| panic!("missing {what}"))
}

#[allow(clippy::panic, reason = "an unexpected status fails the test")]
fn ok_value(result: Result<Value, Failure>, what: &str) -> Value {
    result.unwrap_or_else(|failure| panic!("{what} failed with status {}", failure.status))
}

#[allow(clippy::panic, reason = "an unexpected success fails the test")]
fn failed(result: Result<Value, Failure>, what: &str) -> Failure {
    match result {
        Ok(value) => panic!("{what} succeeded with {value:?}"),
        Err(failure) => failure,
    }
}

#[allow(clippy::panic, reason = "the binding fixture must be readable")]
fn binding() -> BindingTable {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/bn/BNLog.binding");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    BindingTable::parse(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn log_thunk(symbol: &str) -> &'static Entry {
    required(bn_stdlib::library_thunk(symbol), symbol)
}

#[test]
fn thunk_registry_lists_each_bnlog_symbol_once() {
    let table = binding();
    let mut symbols = Vec::new();
    for member in table.members.values() {
        let MemberBinding::Native(native) = member else {
            continue;
        };
        let thunk = log_thunk(&native.symbol);
        assert!(thunk.context_first(), "{}", native.symbol);
        assert_eq!(thunk.symbol(), native.symbol, "{}", native.symbol);
        let mut expected = native.parameters.len();
        let listed = thunk.parameters();
        if native.receiver == Receiver::Instance {
            expected += 1;
            assert_eq!(listed[0], Word::Handle, "{}", native.symbol);
        }
        assert_eq!(listed.len(), expected, "{}", native.symbol);
        let declared = if native.receiver == Receiver::Instance {
            &listed[1..]
        } else {
            listed
        };
        for (parameter, abi_type) in declared.iter().zip(&native.parameters) {
            match abi_type {
                AbiType::Struct => {
                    assert!(
                        matches!(parameter, Word::Struct(name) if !name.is_empty()),
                        "{parameter:?}"
                    );
                }
                AbiType::String => assert_eq!(*parameter, Word::String, "{}", native.symbol),
                AbiType::Int64 => assert_eq!(*parameter, Word::Int64, "{}", native.symbol),
                AbiType::Handle => assert_eq!(*parameter, Word::Handle, "{}", native.symbol),
                other => panic!("BNLog parameter {other:?} has no thunk word"),
            }
        }
        match native.result {
            ResultConvention::VoidOrError => {
                assert_eq!(
                    thunk.result(),
                    ResultShape::VoidOrError,
                    "{}",
                    native.symbol
                );
            }
            ResultConvention::ValueOrError(AbiType::Handle) => {
                assert_eq!(
                    thunk.result(),
                    ResultShape::HandleOrError,
                    "{}",
                    native.symbol
                );
            }
            ResultConvention::ValueOrError(AbiType::String) => {
                assert_eq!(
                    thunk.result(),
                    ResultShape::StringOrError,
                    "{}",
                    native.symbol
                );
            }
            other => panic!("BNLog result {other:?} has no thunk shape"),
        }
        symbols.push(native.symbol.clone());
    }
    for handle in table.handles.values() {
        for symbol in [&handle.retain, &handle.release] {
            let thunk = log_thunk(symbol);
            assert!(thunk.context_first(), "{symbol}");
            assert_eq!(thunk.parameters(), &[Word::Handle], "{symbol}");
            assert_eq!(thunk.result(), ResultShape::Status, "{symbol}");
            symbols.push(symbol.clone());
        }
    }
    symbols.sort();
    let mut unique = symbols.clone();
    unique.dedup();
    assert_eq!(unique, symbols, "one thunk per symbol");
    assert!(
        bn_stdlib::library_thunk("bn_rt_log_missing").is_none(),
        "an unknown symbol has no thunk"
    );
    assert!(
        bn_stdlib::library_thunk("bn_stdlib_fixture_echo").is_none(),
        "the crossing fixture is not a BNLog symbol"
    );
}

#[test]
fn thunk_struct_parameter_is_one_pointer() {
    let info = log_thunk("bn_rt_log_logger_info");
    assert_eq!(
        info.parameters(),
        &[Word::Handle, Word::String, Word::Struct("Event")],
        "Event is one pointer"
    );
    assert_eq!(info.result(), ResultShape::VoidOrError, "info");
    let access = log_thunk("bn_rt_log_logger_access");
    assert_eq!(
        access.parameters(),
        &[Word::Handle, Word::Struct("Apache")],
        "Apache is one pointer"
    );
    let new = log_thunk("bn_rt_log_logger_new");
    assert_eq!(
        new.parameters(),
        &[Word::String, Word::String, Word::String],
        "New takes three strings"
    );
    assert_eq!(new.result(), ResultShape::HandleOrError, "new");
    assert_eq!(
        bn_stdlib::log_event_fields(),
        &[
            FieldKind::String,
            FieldKind::String,
            FieldKind::String,
            FieldKind::String,
            FieldKind::String,
            FieldKind::Int64,
        ],
        "Event fields"
    );
    assert_eq!(
        bn_stdlib::log_apache_fields(),
        &[
            FieldKind::String,
            FieldKind::String,
            FieldKind::String,
            FieldKind::String,
            FieldKind::Int64,
            FieldKind::Int64,
            FieldKind::String,
            FieldKind::String,
        ],
        "Apache fields"
    );
}

fn release(pointer: *const c_char) {
    assert_eq!(bn_rt_str_release(pointer), 0, "release returns success");
}

#[allow(clippy::panic, reason = "a non-string result fails the test")]
fn string_result(value: Value) -> *mut c_char {
    let Value::String(result) = value else {
        panic!("the call returns a STRING, got {value:?}");
    };
    result
}

fn echo_round_trip(ctx: &bn_ctx, report: &bn_report, before: u64) {
    let text = c_string_from_bytes(b"a\0b");
    assert_eq!(
        live_string_count(),
        before + 1,
        "the argument is one string"
    );
    let echo = required(bn_stdlib::string_result_thunk(), "string thunk");
    let result = string_result(ok_value(echo.call(ctx, &[Argument::String(text)]), "echo"));
    let result_text = required(bn_rt::string::string_text(result), "result text");
    assert_eq!(
        result_text.as_bytes(),
        b"a\0b",
        "the result keeps the interior NUL"
    );
    assert_eq!(live_string_count(), before + 2, "argument and result");
    release(text);
    release(result);
    assert_eq!(live_string_count(), before, "both strings released");

    let failing = c_string_from_bytes(FAIL_TEXT.as_bytes());
    let failure = failed(echo.call(ctx, &[Argument::String(failing)]), "echo");
    assert_eq!(failure.status, FAILURE_CODE, "fixture failure code");
    assert_eq!(report.code, failure.status, "the report is this call's");
    assert!(
        !report.operation.is_null(),
        "the report names the operation"
    );
    assert_eq!(
        live_string_count(),
        before + 1,
        "a failure allocates no result"
    );
    release(failing);
    assert_eq!(
        live_string_count(),
        before,
        "the failed argument is released"
    );
}

fn handle_round_trip(ctx: &bn_ctx, report: &bn_report, before: u64) {
    let label = c_string_from_bytes(b"lab");
    let made = ok_value(
        required(bn_stdlib::handle_result_thunk(), "handle thunk")
            .call(ctx, &[Argument::String(label)]),
        "handle",
    );
    assert_eq!(
        made,
        Value::Handle(MADE_HANDLE),
        "the handle is the fixture's"
    );
    assert_eq!(
        live_string_count(),
        before + 1,
        "a handle allocates no string"
    );
    release(label);
    assert_eq!(
        live_string_count(),
        before,
        "the handle argument is released"
    );

    let rejected = c_string_from_bytes(FAIL_TEXT.as_bytes());
    let handle_failure = failed(
        required(bn_stdlib::handle_result_thunk(), "handle thunk")
            .call(ctx, &[Argument::String(rejected)]),
        "handle",
    );
    assert_eq!(
        handle_failure.status, report.code,
        "the handle failure is on this call's report"
    );
    assert_ne!(report.code, 0, "the report records the failure");
    release(rejected);
}

fn logger_calls_restore_the_count(ctx: &bn_ctx, report: &bn_report, before: u64) {
    let created = [
        c_string_from_bytes(b"label"),
        c_string_from_bytes(b"text"),
        c_string_from_bytes(b"stdout"),
    ];
    let opened = failed(
        log_thunk("bn_rt_log_logger_new").call(
            ctx,
            &[
                Argument::String(created[0]),
                Argument::String(created[1]),
                Argument::String(created[2]),
            ],
        ),
        "Logger.New",
    );
    assert_eq!(opened.status, report.code, "New's report is this call's");
    assert_ne!(report.code, 0, "New without a host fails");
    for pointer in created {
        release(pointer);
    }

    let message = c_string_from_bytes(b"hello");
    let event = bn_stdlib::LogEvent {
        service: message,
        request_id: empty_string(),
        route: empty_string(),
        user: empty_string(),
        detail: empty_string(),
        code: 0,
    };
    let logged = failed(
        log_thunk("bn_rt_log_logger_info").call(
            ctx,
            &[
                Argument::Handle(0),
                Argument::String(message),
                Argument::Struct((&raw const event).cast::<()>()),
            ],
        ),
        "Logger.Info",
    );
    assert_eq!(logged.status, report.code, "Info's report is this call's");
    assert_ne!(report.code, 0, "Info on handle 0 fails");
    release(message);
    assert_eq!(live_string_count(), before, "the live count is back");
}

#[test]
fn thunk_string_and_handle_or_error_restore_the_live_count() {
    let before = live_string_count();
    let mut report = bn_report::empty();
    let ctx = bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), &raw mut report);
    echo_round_trip(&ctx, &report, before);
    handle_round_trip(&ctx, &report, before);
    logger_calls_restore_the_count(&ctx, &report, before);
}
