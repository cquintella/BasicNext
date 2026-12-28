// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A parameter list opens with `(` and closes with `)` (0.7.ebnf, `parameters`).
//! A bracket belongs to the type of a parameter only.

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
const SYNTAX_ERROR: &str = "Syntax error";

/// What follows the name of the function: each has one wrong delimiter.
const WRONG: [&str; 9] = [
    "[a AS INTEGER]",
    "(a AS INTEGER]",
    "[a AS INTEGER)",
    "[]",
    "(]",
    "[)",
    "(a AS INTEGER[2)",
    "(f AS FUNCTION(INTEGER] AS INTEGER)",
    "(f AS FUNCTION[INTEGER) AS INTEGER)",
];

/// Every place that declares parameters, with `LIST` where they go.
const PLACES: [&str; 6] = [
    "FUNCTION F LIST AS VOID\nEND FUNCTION\n",
    "ASYNC FUNCTION F LIST AS VOID\nEND FUNCTION\n",
    "INTERFACE I\n    FUNCTION F LIST AS VOID\nEND INTERFACE\n",
    "CLASS C\n    PUBLIC FUNCTION F LIST AS VOID\n    END FUNCTION\nEND CLASS\n",
    "CLASS C\n    PUBLIC STATIC FUNCTION F LIST AS VOID\n    END FUNCTION\nEND CLASS\n",
    "CLASS C\n    PUBLIC FUNCTION CONSTRUCTOR LIST\n    END FUNCTION\nEND CLASS\n",
];

#[test]
fn another_delimiter_is_a_syntax_error_on_both_backends() {
    let directory = TestDir::new("parameter-delimiters").expect("a directory");
    let source = directory.join("main.bn");
    let artifact = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
    for place in PLACES {
        for list in WRONG {
            let program = format!(
                "{}\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
                place.replace(" LIST", list)
            );
            fs::write(&source, &program).expect("the program");
            let mut check = bni();
            check.arg("run").arg(&source);
            let mut build = bnc();
            build.arg(&source).arg("-o").arg(&artifact);
            for (tool, mut command) in [("bni", check), ("bnc", build)] {
                let output = run(&mut command, None, TOOL_TIMEOUT).expect("run");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(
                    !output.status.success() && stderr.contains(SYNTAX_ERROR),
                    "{tool} accepted or refused in another way:\n{program}\n{stderr}"
                );
            }
        }
    }
}

/// Brackets and parentheses inside a type do not end the list.
#[test]
fn a_type_with_its_own_delimiters_is_accepted() {
    let directory = TestDir::new("parameter-types").expect("a directory");
    let source = directory.join("main.bn");
    fs::write(
        &source,
        "FUNCTION Half(n AS INTEGER) AS INTEGER
    RETURN n DIV 2
END FUNCTION

FUNCTION Apply(rows AS INTEGER[2][3], f AS FUNCTION(INTEGER) AS INTEGER, open AS INTEGER[]) AS INTEGER
    RETURN f(rows[1][2]) + LEN(open)
END FUNCTION

FUNCTION Start() AS VOID
    LET rows AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 60]]
    LET open AS INTEGER[4]
    PRINT Apply(rows, Half, open)
END FUNCTION
",
    )
    .expect("the program");
    let artifact = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
    let built = run(
        bnc().arg(&source).arg("-o").arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("bnc");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    for (tool, mut command) in [("bni", bni()), ("bnc", Command::new(&artifact))] {
        if tool == "bni" {
            command.arg("run").arg(&source);
        }
        let output = run(&mut command, None, TOOL_TIMEOUT).expect("run");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "34",
            "{tool}"
        );
    }
}
