// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![allow(
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/library_stops.rs"]
mod library_stops;
#[path = "support/mod.rs"]
mod support;

use std::fmt::Write as _;
use std::fs;
use std::time::Duration;

use library_stops::{Library, Stop};
use support::{TestDir, bnc, run};

#[test]
fn a_direct_library_call_is_not_an_indirect_target() {
    let directory = TestDir::new("library-direct-call-targets").expect("a directory");
    let modules = directory.join("modules/bn");
    fs::create_dir_all(&modules).expect("module directory");
    let mut library = String::new();
    let mut program = String::from(
        "IMPORT BNProbe AS Probe\n\nFUNCTION Identity(value AS INTEGER) AS INTEGER\n    RETURN value\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET callback AS FUNCTION(INTEGER) AS INTEGER = Identity\n",
    );
    for index in 0..60 {
        writeln!(
            library,
            "EXPORT FUNCTION Member{index}() AS INTEGER\n    RETURN {index}\nEND FUNCTION\n"
        )
        .expect("write a declaration");
        writeln!(program, "    PRINT Probe.Member{index}()").expect("write a direct call");
    }
    for index in 0..50 {
        writeln!(program, "    PRINT callback({index})").expect("write an indirect call");
    }
    program.push_str("END FUNCTION\n");
    fs::write(modules.join("BNProbe.bn"), library).expect("library module");
    fs::write(
        modules.join("BNProbe.binding"),
        "binding\t2\narchive\tbn_probe\n",
    )
    .expect("library binding");
    fs::write(directory.join("main.bn"), program).expect("program");
    let output = run(
        bnc()
            .current_dir(directory.path())
            .args(["--emit", "llvm", "main.bn"]),
        None,
        Duration::from_secs(60),
    )
    .expect("emit LLVM");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let llvm = String::from_utf8_lossy(&output.stdout);
    let matched = llvm
        .lines()
        .filter(|line| line.contains("sitehit") && line.contains("icmp"))
        .count();
    assert_eq!(
        matched, 0,
        "{matched} call-site comparisons for direct library calls"
    );
}

#[test]
fn a_library_function_returned_as_a_value_keeps_its_stop_site() {
    Library(
        "EXPORT FUNCTION Divide(divisor AS INTEGER) AS INTEGER\n    RETURN 1 DIV divisor\nEND FUNCTION\n",
    )
    .assert_stop(
        "library-function-returned-as-value",
        "IMPORT BNProbe AS Probe\n\nFUNCTION Get() AS FUNCTION(INTEGER) AS INTEGER\n    RETURN Probe.Divide\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET callback AS FUNCTION(INTEGER) AS INTEGER = Get()\n    PRINT \"before\"\n    PRINT callback(0)\nEND FUNCTION\n",
        &Stop {
            diagnostic: "DIVISION_BY_ZERO",
            place: "main.bn:10:",
            label: "^ zero divisor",
        },
    );
}
