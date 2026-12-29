// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A program that cannot print ends with `OUTPUT_ERROR` and a non-zero status
//! under `bni`, `bnc` and `bnc --dynamic-libraries` (language/0.7/console.md,
//! "Stream macros"). Unix only: the shell closes the streams.

#![cfg(unix)]
#![allow(
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

use std::process::{Command, Output};

use support::{TestDir, bnc, bni};

const ONE_LINE: &str = "FUNCTION Start() AS VOID\n    PRINT \"one\"\nEND FUNCTION\n";
const MANY_LINES: &str = "FUNCTION Start() AS VOID\n    FOR i AS INTEGER = 1 TO 200000\n        PRINT i\n    END FOR\nEND FUNCTION\n";
const ERROR_LINE: &str =
    "FUNCTION Start() AS VOID\n    EPRINT \"gone\"\n    PRINT \"after\"\nEND FUNCTION\n";
const TASK_LINE: &str = "ASYNC FUNCTION Work() AS INTEGER OR Error\n    PRINT \"from the task\"\n    RETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID\n    LET task AS Task OR Error = ASYNC Work()\n    IF task IS Error THEN\n        RETURN\n    END IF\n    LET got AS INTEGER OR Error = AWAIT(task, 20000)\n    IF got IS Error THEN\n        STOP 3\n    END IF\nEND FUNCTION\n";
const OWN_FILE: &str = "IMPORT HOST.FileSystem AS FS\nFUNCTION Start() AS VOID\n    LET file AS FS.File OR Error = FS.Open(\"data\", FS.WRITE)\n    IF file IS FS.File THEN\n        file.Write(\"mine\")\n        LET values AS INTEGER[2] = [1, 2]\n        LET at AS INTEGER = 0\n        WHILE at < 5\n            at = at + 1\n            LET got AS INTEGER = values[at]\n        END WHILE\n    END IF\nEND FUNCTION\n";
const SILENT: &str = "FUNCTION Start() AS VOID\nEND FUNCTION\n";

/// Runs `source` in the three modes, each through `redirection` of a shell.
fn in_every_mode(source: &str, redirection: &str) -> Vec<(&'static str, Output)> {
    let folder = TestDir::new("print-failure").expect("a folder");
    let program = folder.join("program.bn");
    std::fs::write(&program, source).expect("write the program");
    let mut modes = vec![(
        "bni",
        format!("'{}' run program.bn", bni().get_program().to_string_lossy()),
    )];
    for (mode, flags) in [("bnc", &[][..]), ("dynamic", &["--dynamic-libraries"][..])] {
        let built = bnc()
            .args(flags)
            .arg(&program)
            .arg("-o")
            .arg(folder.join(mode))
            .output()
            .expect("run bnc");
        assert!(built.status.success(), "{mode}: {built:?}");
        modes.push((mode, format!("./{mode}")));
    }
    modes
        .into_iter()
        .map(|(mode, command)| {
            let output = Command::new("bash")
                .current_dir(folder.join("."))
                .arg("-c")
                .arg(redirection.replace("PROGRAM", &command))
                .output()
                .expect("run the shell");
            (mode, output)
        })
        .collect()
}

fn stops(source: &str, redirection: &str, reported: bool) {
    for (mode, output) in in_every_mode(source, redirection) {
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{mode}: {output:?}");
        assert!(
            !reported || errors.contains("error[OUTPUT_ERROR]"),
            "{mode}: {errors}"
        );
    }
}

#[test]
fn an_output_closed_before_the_start_is_an_error() {
    stops(ONE_LINE, "PROGRAM >&-", true);
}

#[test]
fn an_error_stream_closed_before_the_start_is_an_error() {
    // Nothing can be reported there: the status tells.
    stops(ERROR_LINE, "PROGRAM 2>&-", false);
}

/// The descriptor is there, but nobody can write to it.
#[test]
fn an_output_open_for_reading_only_is_an_error() {
    stops(ONE_LINE, "PROGRAM 1< /dev/null", true);
    stops(ERROR_LINE, "PROGRAM 2< /dev/null", false);
}

/// With no error stream its number goes to the first file the program opens.
#[test]
fn a_report_does_not_go_to_a_file_of_the_program() {
    for (mode, output) in in_every_mode(OWN_FILE, "PROGRAM 2>&-; status=$?; cat data; exit $status")
    {
        assert_eq!(output.status.code(), Some(1), "{mode}: {output:?}");
        assert_eq!(output.stdout, b"mine", "{mode}: {output:?}");
    }
}

/// The text of a task is written by its caller, where no `PRINT` is left to stop.
#[test]
fn the_lost_output_of_a_task_is_an_error() {
    stops(TASK_LINE, "PROGRAM >&-", true);
}

#[test]
fn a_reader_that_left_is_an_error() {
    stops(
        MANY_LINES,
        "PROGRAM | head -n 1; exit ${PIPESTATUS[0]}",
        true,
    );
}

#[test]
fn a_full_output_is_an_error_also_when_only_the_end_finds_it() {
    stops(
        MANY_LINES,
        "trap '' XFSZ; ulimit -f 1; PROGRAM > full",
        true,
    );
    stops(ONE_LINE, "trap '' XFSZ; ulimit -f 0; PROGRAM > full", true);
}

#[test]
fn a_program_that_loses_no_text_succeeds() {
    for (source, redirection) in [
        (ONE_LINE, "PROGRAM > /dev/null"),
        (ERROR_LINE, "PROGRAM 2> /dev/null"),
        (TASK_LINE, "PROGRAM > /dev/null"),
        (SILENT, "PROGRAM >&- 2>&-"),
    ] {
        for (mode, output) in in_every_mode(source, redirection) {
            assert!(output.status.success(), "{mode} {redirection}: {output:?}");
        }
    }
}
