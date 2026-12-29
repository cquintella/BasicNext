// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one `T OR NA` result of a native member is `FLOAT OR NA`
//! (value-memory-abi.md, "Native member result statuses"). Another scalar is
//! `BINDING_INVALID` on `bni` and `bnc` before the program runs, whether the
//! module signature or a `native` record of the descriptor declares it.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{ProcessOutput, TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const DESCRIPTOR: &str = "binding\t2\narchive\tbn_probe\n";
const PROGRAM: &str = "\
IMPORT BNProbe AS P

FUNCTION Start() AS VOID
    PRINT \"started\"
END FUNCTION
";

/// Every scalar and object result but `FLOAT`, whose `OR NA` has no layout.
const REFUSED: [&str; 17] = [
    "INTEGER",
    "INT8",
    "INT16",
    "INT32",
    "INT64",
    "BYTE",
    "UINT16",
    "UINT32",
    "UINT64",
    "FLOAT32",
    "BOOLEAN",
    "STRING",
    "DATE",
    "TIME",
    "TIMESTAMP",
    "Box",
    "Net.Address",
];

/// A program beside a library whose `Pick` is native and returns `result`.
fn program(result: &str, descriptor: &str) -> TestDir {
    let directory = TestDir::new("native-or-na").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library folder");
    let module = format!(
        "\
IMPORT HOST.NativeHandle AS NativeHandle
IMPORT HOST.Net AS Net

EXPORT CLASS Box EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

EXPORT FUNCTION Pick(row AS INTEGER) AS {result}
END FUNCTION
"
    );
    fs::write(library.join("BNProbe.bn"), module).expect("write the library");
    fs::write(library.join("BNProbe.binding"), descriptor).expect("write the binding");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    directory
}

fn bni_check(directory: &TestDir) -> ProcessOutput {
    let mut command = bni();
    command.args(["check", "main.bn"]);
    finish(command, directory)
}

fn finish(mut command: Command, directory: &TestDir) -> ProcessOutput {
    let mut output =
        run(command.current_dir(directory.path()), None, TOOL_TIMEOUT).expect("run the tool");
    output.accept_expected_status();
    assert!(!output.timed_out, "the tool did not end");
    output
}

/// `bni check`, `bni run`, `bnc` and `bnc --dynamic-libraries` refuse the
/// library with a report that holds each of `fragments`, and nothing runs.
fn assert_refused(directory: &TestDir, case: &str, fragments: &[&str]) {
    let artifact = directory.join("program");
    let compile = |options: &[&str]| {
        let mut command = bnc();
        command.args(options).args(["main.bn", "-o"]).arg(&artifact);
        finish(command, directory)
    };
    let mut interpret = bni();
    interpret.args(["run", "main.bn"]);
    for (mode, output) in [
        ("bni check", bni_check(directory)),
        ("bni run", finish(interpret, directory)),
        ("bnc", compile(&[])),
        ("bnc dynamic", compile(&["--dynamic-libraries"])),
    ] {
        let report = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{case}, {mode}: {report}");
        assert!(output.stdout.is_empty(), "{case}, {mode}: the program ran");
        for fragment in ["BINDING_INVALID", "BNProbe.binding"]
            .iter()
            .chain(fragments)
        {
            assert!(
                report.contains(fragment),
                "{case}, {mode}, no {fragment:?}: {report}"
            );
        }
    }
    assert!(!artifact.exists(), "{case}: bnc wrote an artifact");
}

#[test]
fn native_or_na_a_signature_other_than_float_is_refused() {
    let detail = bn_catalog::text("modules", "binding.detail.na_payload");
    for scalar in REFUSED {
        for result in [format!("{scalar} OR NA"), format!("NA OR {scalar}")] {
            assert_refused(&program(&result, DESCRIPTOR), &result, &["`Pick`", detail]);
        }
    }
}

/// A `stop` record does not make the result valid: this is the shape that
/// `bnc` read as an empty text.
#[test]
fn native_or_na_a_stop_record_does_not_admit_another_scalar() {
    let detail = bn_catalog::text("modules", "binding.detail.na_payload");
    for stop in ["stop\tPick\n", "stop\tPick\tNUMERIC_OVERFLOW\n"] {
        for scalar in ["STRING", "INTEGER", "FLOAT32"] {
            let result = format!("{scalar} OR NA");
            let directory = program(&result, &format!("{DESCRIPTOR}{stop}"));
            assert_refused(&directory, &result, &["`Pick`", detail]);
        }
    }
}

/// A `native` record is refused at its line, whatever the signature says.
#[test]
fn native_or_na_a_native_record_other_than_f64_is_refused() {
    for word in [
        "i32|na",
        "i64|na",
        "bool|na",
        "string|na",
        "handle|na",
        "address|na",
        "string|na|stop:",
        "i64|na|stop:NUMERIC_OVERFLOW",
    ] {
        let record = format!("{DESCRIPTOR}native\tPick\tbn_probe_pick\tstatic\ti32\t{word}\n");
        assert_refused(&program("FLOAT OR NA", &record), word, &["line 3", word]);
    }
}

/// `FLOAT OR NA`, with or without stops, and every `T OR NA OR Error` stay.
#[test]
fn native_or_na_float_and_the_forms_with_an_error_are_accepted() {
    let stopping = format!("{DESCRIPTOR}stop\tPick\tNUMERIC_OVERFLOW\n");
    let explicit = format!("{DESCRIPTOR}native\tPick\tbn_probe_pick\tstatic\ti32\tf64|na|stop:\n");
    for (result, descriptor) in [
        ("FLOAT OR NA", DESCRIPTOR),
        ("NA OR FLOAT", DESCRIPTOR),
        ("FLOAT64 OR NA", DESCRIPTOR),
        ("FLOAT OR NA", &stopping),
        ("FLOAT OR NA", &explicit),
        ("FLOAT OR NA OR Error", DESCRIPTOR),
        ("INTEGER OR NA OR Error", DESCRIPTOR),
        ("INT64 OR NA OR Error", DESCRIPTOR),
        ("BOOLEAN OR NA OR Error", DESCRIPTOR),
        ("STRING OR NA OR Error", DESCRIPTOR),
        ("Error OR NA", DESCRIPTOR),
    ] {
        let output = bni_check(&program(result, descriptor));
        assert!(
            output.status.success(),
            "{result}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
