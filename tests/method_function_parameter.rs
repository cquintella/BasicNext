// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A method takes the parameters a function takes (0.7.ebnf,
//! `parameter-list`): one of a `FUNCTION` type, alone or among others, in a
//! `STATIC` method, an instance method and a `CONSTRUCTOR`. The interpreter
//! and both builds of the compiler print the same.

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

const PROGRAM: &str = "\
FUNCTION Double(n AS INTEGER) AS INTEGER
    RETURN n * 2
END FUNCTION

FUNCTION Add(a AS INTEGER, b AS INTEGER) AS INTEGER
    RETURN a + b
END FUNCTION

FUNCTION Seven() AS INTEGER
    RETURN 7
END FUNCTION

CLASS Runner
    PRIVATE start AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(f AS FUNCTION(INTEGER, INTEGER) AS INTEGER, seed AS INTEGER)
        SELF.start = f(seed, 1)
    END FUNCTION
    PUBLIC STATIC FUNCTION Alone(f AS FUNCTION(INTEGER) AS INTEGER) AS INTEGER
        RETURN f(5)
    END FUNCTION
    PUBLIC STATIC FUNCTION First(f AS FUNCTION(INTEGER, INTEGER) AS INTEGER, n AS INTEGER) AS INTEGER
        RETURN f(n, 10)
    END FUNCTION
    PUBLIC FUNCTION Both(n AS INTEGER, f AS FUNCTION(INTEGER) AS INTEGER, g AS FUNCTION() AS INTEGER) AS INTEGER
        RETURN SELF.start + f(n) + g()
    END FUNCTION
END CLASS

CLASS Louder EXTENDS Runner
    PUBLIC FUNCTION CONSTRUCTOR(f AS FUNCTION(INTEGER, INTEGER) AS INTEGER)
        SUPER(f, 100)
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Both(n AS INTEGER, f AS FUNCTION(INTEGER) AS INTEGER, g AS FUNCTION() AS INTEGER) AS INTEGER
        RETURN 0 - SUPER.Both(n, f, g)
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    PRINT Runner.Alone(Double)
    PRINT Runner.First(Add, 3)
    LET runner AS Runner = NEW Runner(Add, 40)
    PRINT runner.Both(4, Double, Seven)
    LET louder AS Runner = NEW Louder(Add)
    PRINT louder.Both(4, Double, Seven)
END FUNCTION
";
const EXPECTED: &str = "10\n13\n56\n-116\n";

#[test]
fn a_method_calls_the_function_it_receives_in_the_three_modes() {
    let directory = TestDir::new("method-function-parameter").expect("create a test directory");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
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
    for (mode, mut command) in [
        ("bni", on_bni),
        ("bnc static", build("static", &[])),
        ("bnc dynamic", build("dynamic", &["--dynamic-libraries"])),
    ] {
        let output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run {mode}: {error}"));
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            EXPECTED,
            "{mode}"
        );
    }
}

/// The grammar puts one comma between two parameters and none elsewhere, in a
/// function and in a method.
#[test]
fn a_comma_without_a_parameter_is_a_syntax_error() {
    let directory = TestDir::new("parameter-commas").expect("create a test directory");
    for parameters in [
        "a AS INTEGER,",
        ", a AS INTEGER",
        "a AS INTEGER,, b AS INTEGER",
        "f AS FUNCTION(INTEGER) AS INTEGER,",
    ] {
        for program in [
            format!("FUNCTION F({parameters}) AS VOID\nEND FUNCTION\n"),
            format!(
                "CLASS C\n    PUBLIC STATIC FUNCTION F({parameters}) AS VOID\n    END FUNCTION\nEND CLASS\n"
            ),
            format!(
                "CLASS C\n    PUBLIC FUNCTION CONSTRUCTOR({parameters})\n    END FUNCTION\nEND CLASS\n"
            ),
        ] {
            let text = format!("{program}FUNCTION Start() AS VOID\nEND FUNCTION\n");
            fs::write(directory.join("main.bn"), &text).expect("write the program");
            let mut command = bni();
            command
                .args(["check", "main.bn"])
                .current_dir(directory.path());
            let output = run(&mut command, None, TOOL_TIMEOUT).expect("run bni check");
            let report = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "accepted: {text}");
            assert!(report.contains("Syntax error"), "{text}{report}");
        }
    }
}
