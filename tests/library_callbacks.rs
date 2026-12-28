// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where a stop is reported when program code and library bodies call each
//! other: in the callback when program code stops, and at the innermost call of
//! the program when a library body stops, reached by name or through a FUNCTION
//! value. The interpreter and both builds of the compiler give the same report.
//!
//! The library is written in Basic Next only: a `modules/bn` folder beside the
//! program holds it, the first root the module search finds.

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

use support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// `Apply` calls the program back; `Fail` stops in the library, and `Reserve`
/// stops there with a failure the runtime records.
const LIBRARY: &str = "\
EXPORT FUNCTION Apply(f AS FUNCTION(INTEGER) AS INTEGER) AS INTEGER
    RETURN f(0)
END FUNCTION

EXPORT FUNCTION Fail(z AS INTEGER) AS INTEGER
    RETURN 1 DIV z
END FUNCTION

EXPORT FUNCTION Reserve(count AS INTEGER) AS INTEGER
    LET region AS POINTER TO INTEGER[] = NEW INTEGER[count]
    RELEASE region
    RETURN count
END FUNCTION
";
const BINDING: &str = "binding\t2\narchive\tbn_probe\n";

/// [`assert_stop_with`] a division by zero.
fn assert_stop(name: &str, program: &str, place: &str, label: &str) {
    assert_stop_with("DIVISION_BY_ZERO", name, program, place, label);
}

/// Runs `program` in the three modes. Each prints `before`, stops with status 1
/// and reports `diagnostic` at `place` (`main.bn:<line>:<column>`) under
/// `label`, without a word about the library's file; the reports are equal.
fn assert_stop_with(diagnostic: &str, name: &str, program: &str, place: &str, label: &str) {
    let directory = TestDir::new(name).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library folder");
    fs::write(library.join("BNProbe.bn"), LIBRARY).expect("write the library");
    fs::write(library.join("BNProbe.binding"), BINDING).expect("write the binding");
    fs::write(directory.join("main.bn"), program).expect("write the program");

    let mut on_bni = bni();
    on_bni.args(["run", "main.bn"]);
    let build = |name: &str, options: &[&str]| {
        let artifact = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let mut compiler = bnc();
        compiler
            .args(options)
            .args(["main.bn", "-o"])
            .arg(&artifact)
            .current_dir(directory.path());
        let built = run(&mut compiler, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            built.status.success(),
            "bnc {name}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        Command::new(artifact)
    };
    let modes = [
        ("bni", on_bni),
        ("bnc static", build("static", &[])),
        ("bnc dynamic", build("dynamic", &["--dynamic-libraries"])),
    ];
    let reports = modes.map(|(mode, mut command)| {
        let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run {mode}: {error}"));
        output.accept_expected_status();
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "{mode}: {report}");
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, "before\n", "{mode}");
        assert!(
            report.starts_with(&format!("error[{diagnostic}]")),
            "{mode}: {report}"
        );
        assert!(report.contains(place), "{mode}, not at {place}: {report}");
        assert!(report.contains(label), "{mode}, not {label:?}: {report}");
        assert!(!report.contains("BNProbe.bn"), "{mode}: {report}");
        (mode, report)
    });
    let [(_, interpreted), compiled @ ..] = reports;
    for (mode, report) in compiled {
        assert_eq!(report, interpreted, "{mode} and bni");
    }
}

#[test]
fn library_callbacks_a_stop_in_the_callback_is_reported_in_the_callback() {
    assert_stop(
        "library-callbacks-program",
        "\
IMPORT BNProbe AS P

FUNCTION Boom(z AS INTEGER) AS INTEGER
    RETURN 10 DIV z
END FUNCTION

FUNCTION Start() AS VOID
    PRINT \"before\"
    PRINT P.Apply(Boom)
END FUNCTION
",
        "main.bn:4:12",
        "^ zero divisor",
    );
}

#[test]
fn library_callbacks_a_library_body_behind_a_function_value_stops_at_the_call() {
    assert_stop(
        "library-callbacks-value",
        "\
IMPORT BNProbe AS P

FUNCTION Start() AS VOID
    LET g AS FUNCTION(INTEGER) AS INTEGER = P.Fail
    PRINT \"before\"
    PRINT g(0)
END FUNCTION
",
        "main.bn:6:11",
        "^ zero divisor",
    );
}

/// The failures `bn_rt` records (here, of an allocation) have their own texts
/// in a compiled program, and the same place.
#[test]
fn library_callbacks_a_failure_the_runtime_records_stops_at_the_call() {
    assert_stop_with(
        "ALLOCATION_SIZE_INVALID",
        "library-callbacks-recorded",
        "\
IMPORT BNProbe AS P

FUNCTION Start() AS VOID
    PRINT \"before\"
    PRINT P.Reserve(0 - 1)
END FUNCTION
",
        "main.bn:5:11",
        "^ allocation length",
    );
}

#[test]
fn library_callbacks_a_callback_that_calls_the_library_stops_at_its_own_call() {
    assert_stop(
        "library-callbacks-nested",
        "\
IMPORT BNProbe AS P

FUNCTION Boom(z AS INTEGER) AS INTEGER
    RETURN P.Fail(z)
END FUNCTION

FUNCTION Start() AS VOID
    PRINT \"before\"
    PRINT P.Apply(Boom)
END FUNCTION
",
        "main.bn:4:12",
        "^ zero divisor",
    );
}
