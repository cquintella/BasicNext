// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The entry point (0.7.md, "Entry point"): `Start` takes no parameters and
//! returns `VOID`, `INTEGER` or `VOID OR Error`. Any other declaration is
//! `INVALID_START` on `bni check`, `bni run` and `bnc`, before execution:
//! the body, which prints a marker, never runs. The three accepted forms end
//! with the same status on both backends.

use super::support::{ProcessOutput, TestDir, bnc, bni, compile_native, run};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);
const LANGUAGE_ERROR: i32 = 1;
const MARKER: &str = "body ran";
const RETURN_HEADER: &str = "error[INVALID_START]: Invalid FUNCTION Start: FUNCTION Start must return VOID, INTEGER or VOID OR Error";
const PARAMETER_HEADER: &str =
    "error[INVALID_START]: Invalid FUNCTION Start: FUNCTION Start cannot declare parameters";

fn write_source(directory: &TestDir, source: &str) -> PathBuf {
    let path = directory.join("case.bn");
    fs::write(&path, source).expect("write source");
    path
}

fn finished(command: &mut std::process::Command) -> ProcessOutput {
    let mut output = run(command, None, TIMEOUT).expect("run the tool");
    output.accept_expected_status();
    output
}

/// A `Start` declared `header`, whose body prints the marker and then runs
/// `tail`.
fn start(header: &str, tail: &str) -> String {
    format!("FUNCTION {header}\n    PRINT \"{MARKER}\"\n    {tail}\nEND FUNCTION\n")
}

/// `bni check`, `bni run` and `bnc` each refuse `source` with `header` at
/// `1:1`, status 1, nothing printed and no executable written.
fn assert_refused(label: &str, source: &str, header: &str) {
    let directory = TestDir::new(label).expect("create directory");
    let path = write_source(&directory, source);
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let outcomes = [
        ("bni check", finished(bni().arg("check").arg(&path))),
        ("bni run", finished(bni().arg("run").arg(&path))),
        (
            "bnc",
            finished(
                bnc()
                    .current_dir(directory.path())
                    .arg(&path)
                    .arg("-o")
                    .arg(&artifact),
            ),
        ),
    ];
    for (tool, output) in outcomes {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(LANGUAGE_ERROR),
            "{label}, {tool}: status\n{stderr}"
        );
        assert!(
            !stdout.contains(MARKER),
            "{label}, {tool}: the body ran before the refusal"
        );
        let mut lines = stderr.lines();
        assert!(
            lines.by_ref().any(|line| line == header),
            "{label}, {tool}: expected `{header}` in\n{stderr}"
        );
        let location = lines.next().unwrap_or_default();
        assert!(
            location.trim_start().starts_with("--> ") && location.ends_with(":1:1"),
            "{label}, {tool}: expected the declaration at 1:1, got `{location}`"
        );
    }
    assert!(!artifact.exists(), "{label}: bnc wrote an executable");
}

#[test]
fn a_start_of_another_return_type_is_refused_before_it_runs() {
    for (label, header, tail) in [
        ("entry-string", "Start() AS STRING", "RETURN \"x\""),
        ("entry-boolean", "Start() AS BOOLEAN", "RETURN TRUE"),
        ("entry-int8", "Start() AS INT8", "RETURN 3"),
        ("entry-int64", "Start() AS INT64", "RETURN 3"),
        ("entry-byte", "Start() AS BYTE", "RETURN 3"),
        (
            "entry-integer-or-error",
            "Start() AS INTEGER OR Error",
            "RETURN 3",
        ),
        (
            "entry-string-or-null",
            "Start() AS STRING OR NULL",
            "RETURN NULL",
        ),
        ("entry-error", "Start() AS Error", "RETURN CHAR(-1)"),
    ] {
        assert_refused(label, &start(header, tail), RETURN_HEADER);
    }
}

#[test]
fn a_start_with_a_parameter_is_refused_before_it_runs() {
    assert_refused(
        "entry-parameter",
        &start("Start(n AS INTEGER) AS VOID", "RETURN"),
        PARAMETER_HEADER,
    );
}

/// Runs `source` on both backends; each must print the marker and end with
/// `status`.
fn assert_status(label: &str, source: &str, status: i32) {
    let directory = TestDir::new(label).expect("create directory");
    let path = write_source(&directory, source);
    let artifact = compile_native(&path, &directory);
    let outcomes = [
        ("bni", finished(bni().arg("run").arg(&path))),
        ("bnc", finished(&mut std::process::Command::new(&artifact))),
    ];
    for (backend, output) in outcomes {
        assert_eq!(
            output.status.code(),
            Some(status),
            "{label}, {backend}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{MARKER}\n"),
            "{label}, {backend}"
        );
    }
}

#[test]
fn the_three_entry_forms_end_with_their_status_on_both_backends() {
    assert_status("entry-void", &start("Start() AS VOID", "RETURN"), 0);
    assert_status("entry-integer", &start("Start() AS INTEGER", "RETURN 7"), 7);
    assert_status("entry-int32", &start("Start() AS INT32", "RETURN 9"), 9);
    assert_status(
        "entry-void-or-error",
        &start("Start() AS VOID OR Error", "RETURN"),
        0,
    );
    assert_status(
        "entry-void-or-error-failed",
        &start(
            "Start() AS VOID OR Error",
            "LET c AS STRING OR Error = CHAR(-1)\n    IF c IS Error THEN\n        RETURN c\n    END IF",
        ),
        LANGUAGE_ERROR,
    );
}

#[test]
fn a_module_without_start_passes_check() {
    let directory = TestDir::new("entry-none").expect("create directory");
    let path = write_source(
        &directory,
        "FUNCTION Helper() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
    );
    let output = finished(bni().arg("check").arg(&path));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
