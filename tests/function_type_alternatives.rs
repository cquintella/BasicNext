// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A `FUNCTION` type may have an alternative type as a parameter (0.7.ebnf,
//! `function-type`): the `OR` inside its parentheses belongs to the parameter.
//! The interpreter and both builds of the compiler print the same.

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

const PROGRAM: &str = r#"FUNCTION Size(value AS INT64 OR NULL) AS INTEGER
    IF value IS NULL THEN
        RETURN 0
    END IF
    RETURN 64
END FUNCTION

FUNCTION Join(first AS INTEGER OR STRING, second AS STRING OR NULL) AS STRING
    IF first IS STRING AND second IS STRING THEN
        RETURN first + second
    END IF
    RETURN "none"
END FUNCTION

FUNCTION Outer(inner AS FUNCTION(INT64 OR NULL) AS INTEGER) AS INTEGER
    RETURN inner(NULL) + inner(7)
END FUNCTION

FUNCTION Chosen() AS FUNCTION(INT64 OR NULL) AS INTEGER
    RETURN Size
END FUNCTION

CLASS Keeper
    PUBLIC FUNCTION CONSTRUCTOR(join AS FUNCTION(INTEGER OR STRING, STRING OR NULL) AS STRING)
        PRINT join("c", "d")
    END FUNCTION
    PUBLIC FUNCTION Run(join AS FUNCTION(INTEGER OR STRING, STRING OR NULL) AS STRING) AS STRING
        RETURN join("a", "b") + join(1, "b") + join("a", NULL)
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET size AS FUNCTION(INT64 OR NULL) AS INTEGER = Size
    PRINT size(NULL), size(5)
    PRINT Outer(Size), Outer(size)
    LET chosen AS FUNCTION(INT64 OR NULL) AS INTEGER = Chosen()
    PRINT chosen(NULL), chosen(9)
    LET keeper AS Keeper = NEW Keeper(Join)
    PRINT keeper.Run(Join)
    LET apply AS FUNCTION(FUNCTION(INT64 OR NULL) AS INTEGER) AS INTEGER = Outer
    PRINT apply(Size)
END FUNCTION
"#;

const EXPECTED: &str = "0 64\n64 64\n0 64\ncd\nabnonenone\n64\n";

#[test]
fn a_function_type_with_an_alternative_parameter_works_in_the_three_modes() {
    let directory = TestDir::new("function-type-alternatives").expect("a directory");
    let source = directory.join("main.bn");
    fs::write(&source, PROGRAM).expect("the program");
    let same = |how: &str, command: &mut Command| {
        let output = run(command, None, TOOL_TIMEOUT).expect("run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, EXPECTED, "{how}");
    };
    same("bni", bni().arg("run").arg(&source));
    for options in [&[][..], &["--dynamic-libraries"]] {
        let program = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
        let mut build = bnc();
        build.args(options).arg(&source).arg("-o").arg(&program);
        let output = run(&mut build, None, TOOL_TIMEOUT).expect("bnc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "bnc {options:?}: {stderr}");
        same(&format!("bnc {options:?}"), &mut Command::new(&program));
    }
}

/// Types with an `OR` or a comma that has no type on one side.
const INCOMPLETE: [&str; 8] = [
    "INTEGER OR",
    "OR INTEGER",
    "INTEGER OR OR NULL",
    "FUNCTION(INT64 OR) AS VOID",
    "FUNCTION(OR NULL) AS VOID",
    "FUNCTION(INTEGER,) AS VOID",
    "FUNCTION(, INTEGER) AS VOID",
    "FUNCTION(INTEGER OR, INTEGER) AS VOID",
];

/// Where a type is written, with `TYPE` in its place.
const PLACES: [&str; 4] = [
    "FUNCTION F(a AS TYPE) AS VOID\nEND FUNCTION\n",
    "FUNCTION F() AS TYPE\nEND FUNCTION\n",
    "CLASS C\n    PUBLIC a AS TYPE\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
    "FUNCTION F() AS VOID\n    LET a AS TYPE\nEND FUNCTION\n",
];

#[test]
fn an_or_or_a_comma_without_a_type_is_a_syntax_error() {
    let directory = TestDir::new("incomplete-types").expect("a directory");
    let source = directory.join("main.bn");
    let mut accepted = Vec::new();
    for place in PLACES {
        for incomplete in INCOMPLETE {
            let program = place.replace("TYPE", incomplete);
            let text = format!("{program}FUNCTION Start() AS VOID\nEND FUNCTION\n");
            fs::write(&source, text).expect("the program");
            let output =
                run(bni().arg("check").arg(&source), None, TOOL_TIMEOUT).expect("run bni check");
            if !String::from_utf8_lossy(&output.stderr).contains("Syntax error") {
                accepted.push(program);
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "not a syntax error:\n{}",
        accepted.join("\n")
    );
}
