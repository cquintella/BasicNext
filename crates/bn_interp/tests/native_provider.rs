// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The generic native provider: one thunk per descriptor record.

#![allow(
    clippy::panic,
    reason = "a test helper stops with the value that was missing"
)]
#![allow(
    clippy::manual_let_else,
    reason = "the match is the assertion that load was refused"
)]

use std::path::PathBuf;

use bn_abi::thunk::{Entry, FieldKind};
use bn_interp::native_provider::{CallHost, NativeProvider};
use bn_ir::binding::BindingTable;
use bn_rt::Policy;
use bn_rt::string::live_string_count;
use bn_types::IntegerType;
use bn_value::{RecordValue, Value, shared_string};

fn binding_text(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn parse(text: &str) -> BindingTable {
    BindingTable::parse(text).unwrap_or_else(|error| panic!("parse binding: {error}"))
}

fn lookup(symbol: &str) -> Option<&'static Entry> {
    if let Some(entry) = bn_stdlib::library_thunk(symbol) {
        return Some(entry);
    }
    match symbol {
        "bn_stdlib_fixture_echo" => bn_stdlib::string_result_thunk(),
        "bn_stdlib_fixture_handle" => bn_stdlib::handle_result_thunk(),
        _ => None,
    }
}

fn fields(name: &str) -> Option<&'static [FieldKind]> {
    match name {
        "Event" => Some(bn_stdlib::log_event_fields()),
        "Apache" => Some(bn_stdlib::log_apache_fields()),
        _ => None,
    }
}

fn load(library: &str, path: &str, text: &str) -> Result<NativeProvider, bn_diag::Diagnostic> {
    NativeProvider::load(library, path, &parse(text), lookup, fields)
}

fn host(output: &mut Vec<u8>) -> CallHost<'_> {
    CallHost {
        output,
        policy: Policy::unrestricted(),
        console: true,
        filesystem: true,
    }
}

#[allow(clippy::panic, reason = "a wrong load result fails the test")]
fn refused(result: Result<NativeProvider, bn_diag::Diagnostic>, symbol: &str) {
    let error = match result {
        Ok(_) => panic!("{symbol} was accepted"),
        Err(error) => error,
    };
    assert_eq!(error.code, "BINDING_INVALID", "diagnostic code");
    assert!(
        error.message.contains(symbol),
        "detail names {symbol}: {}",
        error.message
    );
}

#[test]
fn native_provider_loads_each_bnlog_symbol() {
    let text = binding_text("modules/bn/BNLog.binding");
    let _provider = load("BNLog", "BNLog.binding", &text)
        .unwrap_or_else(|error| panic!("BNLog binding loads: {} {}", error.code, error.message));
}

#[test]
fn native_provider_refuses_a_missing_thunk_at_load() {
    let text = "\
binding\t1
abi\t0
archive\tbn_stdlib
native\tFoo.Bar\tbn_rt_log_missing\tstatic\tstring\tvoid|error
";
    refused(load("Foo", "missing.binding", text), "bn_rt_log_missing");
}

#[test]
fn native_provider_refuses_a_thunk_whose_types_differ() {
    let text = "\
binding\t1
abi\t0
archive\tbn_stdlib
native\tFoo.Bar\tbn_stdlib_fixture_echo\tstatic\ti64\tvoid|error
";
    refused(load("Foo", "shape.binding", text), "bn_stdlib_fixture_echo");
}

#[test]
fn native_provider_marshals_string_handle_struct_and_the_report() {
    let text = "\
binding\t1
abi\t0
archive\tbn_stdlib
native\tEcho.Run\tbn_stdlib_fixture_echo\tstatic\tstring\tstring|error
native\tEcho.Make\tbn_stdlib_fixture_handle\tstatic\tstring\thandle|error
";
    let log_text = binding_text("modules/bn/BNLog.binding");
    let echo = load("Echo", "echo.binding", text)
        .unwrap_or_else(|error| panic!("echo loads: {}", error.message));
    let log = load("BNLog", "BNLog.binding", &log_text)
        .unwrap_or_else(|error| panic!("log loads: {}", error.message));
    let before = live_string_count();
    let mut output = Vec::new();

    let copied = echo
        .invoke(
            host(&mut output),
            "Echo.Run",
            &[Value::String(shared_string("a\0b"))],
        )
        .unwrap_or_else(|error| panic!("echo: {}", error.message));
    let Value::String(text) = copied else {
        panic!("echo returns a string, got {copied:?}");
    };
    assert_eq!(text.as_ref(), "a\0b", "interior NUL is preserved");
    assert_eq!(live_string_count(), before, "echo releases its strings");

    let failed = echo
        .invoke(
            host(&mut output),
            "Echo.Run",
            &[Value::String(shared_string("fail"))],
        )
        .unwrap_or_else(|error| panic!("fail echo: {}", error.message));
    let Value::Error { code, message, .. } = failed else {
        panic!("a failing thunk is Value::Error, got {failed:?}");
    };
    assert_eq!(code, 1, "report code");
    assert!(!message.is_empty(), "the report message is on the error");

    let made = echo
        .invoke(
            host(&mut output),
            "Echo.Make",
            &[Value::String(shared_string("n"))],
        )
        .unwrap_or_else(|error| panic!("handle: {}", error.message));
    match made {
        Value::LibraryHandle { provider, id, .. } => {
            assert_eq!(provider.as_ref(), "Echo", "library of the handle");
            assert_eq!(id, 42, "handle id");
        }
        other => panic!("handle result, got {other:?}"),
    }

    let event = Value::Record {
        record: RecordValue::new(
            "Event",
            vec![
                Value::String(shared_string("svc")),
                Value::String(shared_string("")),
                Value::String(shared_string("")),
                Value::String(shared_string("")),
                Value::String(shared_string("")),
                Value::Integer(0, IntegerType::Int64),
            ],
        ),
    };
    let info = log
        .invoke(
            host(&mut output),
            "Logger.Info",
            &[
                Value::LibraryHandle {
                    provider: shared_string("BNLog"),
                    kind: shared_string("Logger"),
                    id: 0,
                },
                Value::String(shared_string("hello")),
                event,
            ],
        )
        .unwrap_or_else(|error| panic!("info: {}", error.message));
    let Value::Error { message, .. } = info else {
        panic!("unknown logger is Value::Error, got {info:?}");
    };
    assert!(
        message.contains("invalid"),
        "the export read the struct and reported the handle: {message}"
    );
    assert_eq!(
        live_string_count(),
        before,
        "the call restores the live count"
    );
}
