// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `Error.Code` a native library's report gives (language/0.7/error.md,
//! BDFL decision, 2026-12-13): the reported code when positive, else 1, and
//! never the status the member returns. Both backends run the same program
//! against the real `BNAbiShapes` C fixture; a stop is not an `Error` and
//! keeps its diagnostic.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// One line per report: the label, then `Error.Code`.
const CODES_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S

FUNCTION Show(label AS STRING, outcome AS VOID OR Error) AS VOID
    IF outcome IS Error THEN
        PRINT label, outcome.Code
    ELSE
        PRINT label, \"no error\"
    END IF
END FUNCTION

FUNCTION ShowInt(label AS STRING, outcome AS INTEGER OR Error) AS VOID
    IF outcome IS Error THEN
        PRINT label, outcome.Code
    ELSE
        PRINT label, \"no error\"
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    Show(\"positive\", S.Shapes.ReportCode(5, TRUE))
    Show(\"largest\", S.Shapes.ReportCode(2147483647, TRUE))
    Show(\"zero\", S.Shapes.ReportCode(0, TRUE))
    Show(\"negative\", S.Shapes.ReportCode(-6, TRUE))
    Show(\"smallest\", S.Shapes.ReportCode(-2147483647 - 1, TRUE))
    Show(\"absent, negative status\", S.Shapes.ReportCode(-6, FALSE))
    Show(\"absent, positive status\", S.Shapes.ReportCode(5, FALSE))
    ShowInt(\"int positive\", S.Shapes.ReportInt(5, TRUE))
    ShowInt(\"int zero\", S.Shapes.ReportInt(0, TRUE))
    ShowInt(\"int negative\", S.Shapes.ReportInt(-6, TRUE))
    ShowInt(\"int absent\", S.Shapes.ReportInt(5, FALSE))
END FUNCTION
";

const CODES_OUTPUT: &str = "\
positive 5
largest 2147483647
zero 1
negative 1
smallest 1
absent, negative status 1
absent, positive status 1
int positive 5
int zero 1
int negative 1
int absent 1
";

/// A positive report keeps the operation, message and cause it named.
const FIELDS_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    LET outcome AS VOID OR Error = S.Shapes.ReportCode(-6, TRUE)
    IF outcome IS Error THEN
        PRINT outcome.Code, outcome.Operation, outcome.Message, outcome.Cause
    END IF
END FUNCTION
";

const FIELDS_OUTPUT: &str = "1 BNAbiShapes.Shapes.ReportCode reported code chosen by the caller\n";

/// A stop member is not an `Error`: the report's stop status still stops the
/// program with the diagnostic it names.
const STOP_PROGRAM: &str = "\
IMPORT BNAbiShapes AS S

FUNCTION Start() AS VOID
    PRINT \"before\"
    PRINT S.Shapes.StopDeclared(-1)
    PRINT \"after\"
END FUNCTION
";

fn shapes_program(label: &str, program: &str) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    fs::copy(
        fixtures.join("BNAbiShapes.bn"),
        library.join("BNAbiShapes.bn"),
    )
    .expect("copy the shapes module");
    fs::copy(
        fixtures.join("abi_shapes.binding"),
        library.join("BNAbiShapes.binding"),
    )
    .expect("copy the shapes descriptor");
    fs::write(directory.join("main.bn"), program).expect("write the program");
    directory
}

/// Exit status, stdout and stderr of the program under `backend`.
fn outcome_of(directory: &TestDir, backend: &str) -> (Option<i32>, String, String) {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg(&entry);
        command
    } else {
        let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let mut compile = bnc();
        compile
            .arg(&entry)
            .arg("-o")
            .arg(&artifact)
            .current_dir(directory.path());
        let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            compiled.status.success(),
            "bnc: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    let mut output = run(&mut command, None, TOOL_TIMEOUT).expect("run the program");
    output.accept_expected_status();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[track_caller]
fn assert_prints_on_both_backends(label: &str, program: &str, expected: &str) {
    let directory = shapes_program(label, program);
    for backend in ["bni", "bnc"] {
        let (status, stdout, stderr) = outcome_of(&directory, backend);
        assert_eq!(status, Some(0), "{backend}: {stderr}");
        assert!(stderr.is_empty(), "{backend} unexpected stderr: {stderr}");
        assert_eq!(stdout, expected, "{backend}");
    }
}

#[test]
fn a_reported_code_is_the_error_code_only_when_positive_on_both_backends() {
    assert_prints_on_both_backends("error-rule-codes", CODES_PROGRAM, CODES_OUTPUT);
}

#[test]
fn a_non_positive_code_keeps_the_reported_texts_on_both_backends() {
    assert_prints_on_both_backends("error-rule-fields", FIELDS_PROGRAM, FIELDS_OUTPUT);
}

#[test]
fn a_stop_report_still_stops_with_its_diagnostic_on_both_backends() {
    let directory = shapes_program("error-rule-stop", STOP_PROGRAM);
    let interpreted = outcome_of(&directory, "bni");
    let compiled = outcome_of(&directory, "bnc");
    for (backend, (status, stdout, stderr)) in [("bni", &interpreted), ("bnc", &compiled)] {
        assert_eq!(*status, Some(1), "{backend}: {stderr}");
        assert_eq!(stdout, "before\n", "{backend}");
        assert!(
            stderr.contains("error[NUMERIC_OVERFLOW]"),
            "{backend}: {stderr}"
        );
    }
    assert_eq!(interpreted.2, compiled.2, "same diagnostic");
}
