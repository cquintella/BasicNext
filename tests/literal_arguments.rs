// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A numeric literal given as an argument has the type of the parameter: the
//! declared one, or the member it takes of an alternative type (0.7.md, "Numeric
//! literals in alternative types"). The interpreter and both builds of the
//! compiler print the same.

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

fn assert_all_print(label: &str, program: &str, expected: &str) {
    let directory = TestDir::new(label).expect("a directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("the program");
    let same = |how: &str, command: &mut Command| {
        let output = run(command, None, TOOL_TIMEOUT).expect("run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, expected, "{how}");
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

/// A parameter of an alternative type, a literal, and the member it takes.
const MEMBERS: [(&str, &str, &str); 10] = [
    ("INT64 OR NULL", "5", "INT64"),
    ("INT64 OR NULL", "-5", "INT64"),
    ("INT64 OR NULL", "2 * 3", "INT64"),
    ("INT64 OR NULL", "5000000000", "INT64"),
    ("BYTE OR STRING", "200", "BYTE"),
    ("FLOAT32 OR NULL", "0.1", "FLOAT32"),
    ("FLOAT32 OR INTEGER", "-0.1", "FLOAT32"),
    ("INTEGER OR INT64", "5", "INTEGER"),
    ("FLOAT32 OR FLOAT", "0.1", "FLOAT"),
    ("INT64 OR Error", "9", "INT64"),
];

/// Every way to pass an argument: a function, a `FUNCTION` value, a method, a
/// `STATIC` one, a `CONSTRUCTOR`, a method behind an `INTERFACE` and a task.
#[test]
fn a_literal_argument_is_the_member_it_takes() {
    let (mut program, mut calls, mut expected) = (String::new(), String::new(), String::new());
    for (index, (declared, literal, member)) in MEMBERS.into_iter().enumerate() {
        program.push_str(&format!(
            "INTERFACE Asker{index}
    FUNCTION Ask(value AS {declared}) AS VOID
END INTERFACE

FUNCTION Ask{index}(value AS {declared}) AS VOID
    PRINT \"{index}\", value IS {member}
END FUNCTION

CLASS Box{index} IMPLEMENTS Asker{index}
    PUBLIC FUNCTION CONSTRUCTOR(value AS {declared})
        PRINT \"constructor\", value IS {member}
    END FUNCTION
    PUBLIC FUNCTION Ask(value AS {declared}) AS VOID
        PRINT \"method\", value IS {member}
    END FUNCTION
    PUBLIC STATIC FUNCTION Tell(value AS {declared}) AS VOID
        PRINT \"static\", value IS {member}
    END FUNCTION
END CLASS

FUNCTION Behind{index}(asker AS Asker{index}) AS VOID
    asker.Ask({literal})
END FUNCTION

"
        ));
        calls.push_str(&format!(
            "    Ask{index}({literal})
    Box{index}.Tell({literal})
    LET box{index} AS Box{index} = NEW Box{index}({literal})
    box{index}.Ask({literal})
    Behind{index}(box{index})
"
        ));
        expected.push_str(&format!(
            "{index} TRUE\nstatic TRUE\nconstructor TRUE\nmethod TRUE\nmethod TRUE\n"
        ));
    }
    let program = format!("{program}FUNCTION Start() AS VOID\n{calls}END FUNCTION\n");
    assert_all_print("literal-members", &program, &expected);
}

/// `0.1` in a `FLOAT32` parameter is the `FLOAT32` nearest to it, not the
/// `FLOAT` the literal is elsewhere.
#[test]
fn a_literal_argument_has_the_precision_and_the_width_of_the_parameter() {
    assert_all_print(
        "literal-width",
        r#"CLASS Meter
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Read(value AS FLOAT32) AS VOID
        LET stored AS FLOAT32 = 0.1
        PRINT "method", value AS FLOAT, value = stored
    END FUNCTION
END CLASS

FUNCTION Single(value AS FLOAT32) AS VOID
    LET stored AS FLOAT32 = 0.1
    PRINT "function", value AS FLOAT, value = stored
END FUNCTION

FUNCTION Wide(value AS INT64) AS VOID
    PRINT "wide", value * 1000000000
END FUNCTION

FUNCTION Pass(call AS FUNCTION(FLOAT32) AS VOID) AS VOID
    call(0.1)
END FUNCTION

ASYNC FUNCTION Later(value AS FLOAT32) AS FLOAT OR Error
    RETURN value AS FLOAT
END FUNCTION

FUNCTION Start() AS VOID
    Single(0.1)
    Pass(Single)
    LET meter AS Meter = NEW Meter()
    meter.Read(0.1)
    Wide(5)
    Wide(-5)
    LET task AS Task OR Error = ASYNC Later(0.1)
    IF task IS Task THEN
        LET read AS FLOAT OR Error = AWAIT task(10000)
        IF read IS FLOAT THEN
            PRINT "task", read
        END IF
    END IF
END FUNCTION
"#,
        "function 0.10000000149011612 TRUE\n\
         function 0.10000000149011612 TRUE\n\
         method 0.10000000149011612 TRUE\n\
         wide 5000000000\n\
         wide -5000000000\n\
         task 0.10000000149011612\n",
    );
}
