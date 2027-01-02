// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A function of the program that the destructor of a native library object
//! calls runs when a `DESTRUCTOR` would (0.7.md, "Zero strong → destructor"):
//! in order at a release, and not while a diagnostic ends the run or at the end
//! of the run's program. The library is `BNAbiShapes`, written in C.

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

use support::{ProcessOutput, TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// `Seen` and `Breaks` are what a `Notifier` calls when it goes; `Keep` holds
/// one for as long as the program of its run lasts.
const DECLARATIONS: &str = "\
IMPORT BNAbiShapes AS S

CLASS Keep
    PUBLIC STATIC note AS S.Notifier OR NULL = NULL
END CLASS

FUNCTION Seen(n AS INT64) AS VOID
    PRINT \"seen\", n
END FUNCTION

FUNCTION Breaks(n AS INT64) AS VOID
    LET zero AS INT64 = n - n
    PRINT \"wrong\", n DIV zero
END FUNCTION

";

/// What `bni` and `bnc` give for [`DECLARATIONS`] and `body`.
fn outputs(name: &str, body: &str) -> [(&'static str, ProcessOutput); 2] {
    let directory = TestDir::new(name).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library folder");
    let fixtures = workspace_root().join("libraries/bn_distribution/fixtures");
    for (from, to) in [
        ("BNAbiShapes.bn", "BNAbiShapes.bn"),
        ("abi_shapes.binding", "BNAbiShapes.binding"),
    ] {
        fs::copy(fixtures.join(from), library.join(to)).expect("copy the library");
    }
    fs::write(directory.join("main.bn"), format!("{DECLARATIONS}{body}"))
        .expect("write the program");
    let mut interpreted = bni();
    interpreted.args(["run", "main.bn"]);
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut compiler = bnc();
    compiler
        .args(["main.bn", "-o"])
        .arg(&artifact)
        .current_dir(directory.path());
    let built = run(&mut compiler, None, TOOL_TIMEOUT).expect("run bnc");
    assert!(
        built.status.success(),
        "bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    [("bni", interpreted), ("bnc", Command::new(artifact))].map(|(mode, mut command)| {
        let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run {mode}: {error}"));
        output.accept_expected_status();
        (mode, output)
    })
}

/// Both backends end `body` with `status` and write `stdout`, and report one
/// `diagnostic` or none.
fn assert_runs(name: &str, body: &str, status: i32, stdout: &str, diagnostic: Option<&str>) {
    for (mode, output) in outputs(name, body) {
        let report = String::from_utf8_lossy(&output.stderr);
        let written = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(written, stdout, "{mode}: {report}");
        assert_eq!(output.status.code(), Some(status), "{mode}: {report}");
        assert_eq!(
            report.matches("error[").count(),
            usize::from(diagnostic.is_some()),
            "{mode}: {report}"
        );
        if let Some(diagnostic) = diagnostic {
            assert!(
                report.contains(&format!("error[{diagnostic}]")),
                "{mode}: {report}"
            );
        }
    }
}

/// A `Start` that runs `Work(argument)` as a task and prints what it gives.
fn awaited(work: &str, argument: i32) -> String {
    format!(
        "{work}
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Work, {argument})
    IF task IS Task THEN
        LET result AS INTEGER OR Error = AWAIT(task, 30000)
        PRINT \"failed\", result IS Error
    END IF
END FUNCTION
"
    )
}

/// `Use` makes a `Notifier` that calls `Seen`, and divides by its argument;
/// `Work` goes on after it.
const USE_AND_WORK: &str = "\
FUNCTION Use(z AS INTEGER) AS INTEGER
    LET note AS S.Notifier = NEW S.Notifier()
    LET set AS VOID OR Error = note.Watch(Seen)
    PRINT \"refused\", set IS Error
    RETURN 10 DIV z
END FUNCTION

FUNCTION Work(z AS INTEGER) AS INTEGER
    LET result AS INTEGER = Use(z)
    PRINT \"went on with\", result
    RETURN result
END FUNCTION
";

#[test]
fn a_failed_task_stays_failed_when_a_native_destructor_calls_back() {
    assert_runs(
        "destructor-callback-failure",
        &awaited(USE_AND_WORK, 0),
        0,
        "refused FALSE\nfailed TRUE\n",
        Some("DIVISION_BY_ZERO"),
    );
}

#[test]
fn a_native_destructor_calls_back_in_order_in_a_task() {
    assert_runs(
        "destructor-callback-task",
        &awaited(USE_AND_WORK, 5),
        0,
        "refused FALSE\nseen 7\nwent on with 2\nfailed FALSE\n",
        None,
    );
}

#[test]
fn a_native_destructor_calls_back_in_order_in_the_program() {
    assert_runs(
        "destructor-callback-program",
        &format!("{USE_AND_WORK}\nFUNCTION Start() AS VOID\n    PRINT Work(5)\nEND FUNCTION\n"),
        0,
        "refused FALSE\nseen 7\nwent on with 2\n2\n",
        None,
    );
}

#[test]
fn a_diagnostic_in_the_function_called_back_ends_that_function_only() {
    assert_runs(
        "destructor-callback-breaks",
        "\
FUNCTION Use() AS VOID
    LET note AS S.Notifier = NEW S.Notifier()
    LET set AS VOID OR Error = note.Watch(Breaks)
    PRINT \"refused\", set IS Error
END FUNCTION

FUNCTION Start() AS VOID
    Use()
    PRINT \"after\"
END FUNCTION
",
        0,
        "refused FALSE\nafter\n",
        Some("DIVISION_BY_ZERO"),
    );
}

#[test]
fn stop_keeps_its_status_when_a_native_destructor_calls_back() {
    assert_runs(
        "destructor-callback-stop",
        "\
FUNCTION Use(code AS INTEGER) AS INTEGER
    LET note AS S.Notifier = NEW S.Notifier()
    LET set AS VOID OR Error = note.Watch(Seen)
    PRINT \"refused\", set IS Error
    IF code > 0 THEN
        STOP code
    END IF
    RETURN code
END FUNCTION

FUNCTION Start() AS VOID
    PRINT \"went on with\", Use(3)
END FUNCTION
",
        3,
        "refused FALSE\nseen 7\n",
        None,
    );
}

/// The object outlives the function of the run: its program has ended when it
/// goes, as for a `DESTRUCTOR`.
#[test]
fn nothing_is_called_back_at_the_end_of_a_program() {
    let work = "\
FUNCTION Work(z AS INTEGER) AS INTEGER
    LET note AS S.Notifier = NEW S.Notifier()
    LET set AS VOID OR Error = note.Watch(Seen)
    PRINT \"refused\", set IS Error
    Keep.note = note
    RETURN z
END FUNCTION
";
    assert_runs(
        "destructor-callback-end-of-task",
        &awaited(work, 4),
        0,
        "refused FALSE\nfailed FALSE\n",
        None,
    );
    assert_runs(
        "destructor-callback-end-of-program",
        &format!("{work}\nFUNCTION Start() AS VOID\n    PRINT Work(4)\nEND FUNCTION\n"),
        0,
        "refused FALSE\n4\n",
        None,
    );
}
