// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A trap inside a library member written in BN is reported at the
//! program's call into that member, with the trap's own label (error.md).
//! `bnc` must agree with `bni` on the line and on the label, and the call
//! site belongs to the thread that made the call: an `ASYNC` task inside the
//! same member does not move the place `Start`'s trap is reported at.
//!
//! Each test builds its own standard library: a `modules/bn` directory above
//! the entry file holding `BNProbe.bn` and its binding descriptor, the first
//! root the module search finds.

use std::fs;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// A member written in BN that spins `spins` times, then divides by
/// `divisor`; the loop works on a `FLOAT` so the optimiser cannot fold it.
const PROBE_MODULE: &str = "\
EXPORT FUNCTION Apply(divisor AS INTEGER, spins AS INTEGER) AS INTEGER
    LET x AS FLOAT = 1.0
    FOR i AS INTEGER = 1 TO spins
        x = x * 1.0000001 + 0.5
    END FOR
    IF x < 0.0 THEN
        RETURN 0
    END IF
    RETURN 1 DIV divisor
END FUNCTION
";

/// The descriptor that makes `BNProbe` a library: its bodies are library
/// bodies, and a trap in them is reported at the program's call.
const PROBE_BINDING: &str = "binding\t2\narchive\tbn_probe\n";

/// `Start` calls the member with a zero divisor at line 5, column 11.
const PLAIN_PROGRAM: &str = "\
IMPORT BNProbe AS P

FUNCTION Start() AS VOID
    LET zero AS INTEGER = 0
    PRINT P.Apply(zero, 1)
END FUNCTION
";

/// The task first spins in program code, then enters the member for far
/// longer than `Start` takes; `Start` enters the member at once and divides
/// by zero at line 17, column 11. With one process-wide call site the
/// task's entry, which comes after `Start`'s, replaced it. With a call site
/// per thread the result does not depend on the order, so the counts only
/// make the faulty order the likely one.
fn task_program(lead: u64, task_spins: u64, start_spins: u64) -> String {
    format!(
        "\
IMPORT BNProbe AS P

ASYNC FUNCTION Busy() AS INTEGER OR Error
    LET x AS FLOAT = 1.0
    FOR i AS INTEGER = 1 TO {lead}
        x = x * 1.0000001 + 0.5
    END FOR
    IF x < 0.0 THEN
        RETURN 0
    END IF
    RETURN P.Apply(1, {task_spins})
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC Busy()
    PRINT t IS Error
    PRINT P.Apply(0, {start_spins})
END FUNCTION
"
    )
}

fn program_with_probe(label: &str, program: &str) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    fs::write(library.join("BNProbe.bn"), PROBE_MODULE).expect("write BNProbe.bn");
    fs::write(library.join("BNProbe.binding"), PROBE_BINDING).expect("write BNProbe.binding");
    fs::write(directory.join("main.bn"), program).expect("write the program");
    directory
}

/// Standard error of `bni run main.bn`, which must stop with status 1.
fn bni_stderr(directory: &TestDir) -> String {
    let mut command = bni();
    command.arg("run").arg("main.bn");
    failing_stderr("bni", &mut command, directory)
}

/// Builds `main.bn` with `bnc`; returns the executable.
fn bnc_build(directory: &TestDir) -> std::path::PathBuf {
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut command = bnc();
    command.arg("main.bn").arg("-o").arg(&artifact);
    let output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
        .unwrap_or_else(|error| panic!("run bnc: {error}"));
    assert!(
        output.status.success(),
        "bnc failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    artifact
}

fn failing_stderr(
    backend: &str,
    command: &mut std::process::Command,
    directory: &TestDir,
) -> String {
    let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
        .unwrap_or_else(|error| panic!("run {backend}: {error}"));
    output.accept_expected_status();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.timed_out, "{backend} did not end:\n{stderr}");
    assert_eq!(output.status.code(), Some(1), "{backend}:\n{stderr}");
    stderr
}

/// The location line and the caret line of the `DIVISION_BY_ZERO` report.
fn location_and_label(backend: &str, stderr: &str) -> (String, String) {
    assert!(
        stderr.starts_with("error[DIVISION_BY_ZERO]"),
        "{backend}:\n{stderr}"
    );
    let location = stderr
        .lines()
        .find(|line| line.trim_start().starts_with("-->"))
        .unwrap_or_else(|| panic!("{backend} names no location:\n{stderr}"));
    let caret = stderr
        .lines()
        .find(|line| line.contains('^'))
        .unwrap_or_else(|| panic!("{backend} marks no column:\n{stderr}"));
    let location = location.rsplit(['/', '\\']).next().unwrap_or(location);
    (location.to_owned(), caret.trim().to_owned())
}

#[test]
fn library_call_site_trap_in_a_library_body_has_the_trap_label_on_both_backends() {
    let directory = program_with_probe("library-call-site-label", PLAIN_PROGRAM);
    let interpreted = bni_stderr(&directory);
    let artifact = bnc_build(&directory);
    let compiled = failing_stderr(
        "bnc",
        &mut std::process::Command::new(&artifact),
        &directory,
    );

    let expected = (
        "main.bn:5:11".to_owned(),
        "|           ^ zero divisor".to_owned(),
    );
    assert_eq!(location_and_label("bni", &interpreted), expected);
    assert_eq!(location_and_label("bnc", &compiled), expected);
    assert_eq!(compiled, interpreted, "the two reports differ");
}

#[test]
fn library_call_site_a_task_in_the_member_does_not_move_starts_call_site() {
    let expected = (
        "main.bn:17:11".to_owned(),
        "|           ^ zero divisor".to_owned(),
    );

    // bni runs the same program with counts it finishes quickly.
    let directory = program_with_probe("library-call-site-task-bni", &task_program(10, 2_000, 1));
    assert_eq!(location_and_label("bni", &bni_stderr(&directory)), expected);

    let directory = program_with_probe(
        "library-call-site-task-bnc",
        &task_program(2_000_000, 2_000_000_000, 200_000_000),
    );
    let artifact = bnc_build(&directory);
    for attempt in 1..=20 {
        let stderr = failing_stderr(
            "bnc",
            &mut std::process::Command::new(&artifact),
            &directory,
        );
        assert_eq!(
            location_and_label("bnc", &stderr),
            expected,
            "run {attempt} of 20:\n{stderr}"
        );
    }
}
