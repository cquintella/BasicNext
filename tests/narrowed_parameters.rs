// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A parameter of an alternative type keeps its declared type where a test
//! narrows it (0.7.md, "Union narrowing"), also when the first use of it is
//! the narrowed one, on the right of an `AND`. The interpreter and both builds
//! of the compiler print the same.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fmt::Write as _;
use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// Two members, a value of each as an expression, and how each one prints.
const PAIRS: [(&str, &str, &str, &str, &str, &str); 10] = [
    ("INTEGER", "INT64", "7", "wide", "7", "5000000000"),
    ("INTEGER", "UINT32", "-7", "unsigned", "-7", "4000000000"),
    ("BYTE", "INTEGER", "small", "300", "200", "300"),
    ("UINT32", "INTEGER", "unsigned", "-5", "4000000000", "-5"),
    ("INTEGER", "FLOAT", "7", "1.5", "7", "1.5"),
    ("INTEGER", "STRING", "7", "\"text\"", "7", "text"),
    ("INTEGER", "BOOLEAN", "7", "TRUE", "7", "TRUE"),
    ("STRING", "FLOAT", "\"text\"", "1.5", "text", "1.5"),
    ("FLOAT", "INT64", "0.25", "wide", "0.25", "5000000000"),
    ("STRING", "BOOLEAN", "\"\"", "FALSE", "", "FALSE"),
];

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

#[test]
fn a_parameter_narrowed_on_the_right_of_an_and_keeps_its_value() {
    let (mut functions, mut calls, mut expected) = (String::new(), String::new(), String::new());
    for (index, (first, second, one, other, prints_one, prints_other)) in
        PAIRS.into_iter().enumerate()
    {
        write!(
            functions,
            "FUNCTION Show{index}(on AS BOOLEAN, value AS {first} OR {second}) AS VOID
    IF on AND value IS {first} THEN
        PRINT \"{first}\", value
    END IF
    IF on AND value IS {second} THEN
        PRINT \"{second}\", value
    END IF
END FUNCTION

"
        )
        .expect("a string");
        write!(calls,
            "    Show{index}(TRUE, {one})\n    Show{index}(TRUE, {other})\n    Show{index}(FALSE, {one})\n"
        ).expect("a string");
        write!(expected, "{first} {prints_one}\n{second} {prints_other}\n").expect("a string");
    }
    let program = format!(
        "{functions}FUNCTION Start() AS VOID
    LET wide AS INT64 = 5000000000
    LET unsigned AS UINT32 = 4000000000
    LET small AS BYTE = 200
{calls}END FUNCTION
"
    );
    assert_all_print("narrowed-pairs", &program, &expected);
}

/// The narrowed value is used in an operation, and the whole value is passed on.
#[test]
fn a_narrowed_parameter_of_a_method_is_computed_passed_and_returned() {
    assert_all_print(
        "narrowed-methods",
        r#"CLASS Animal
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION Name() AS STRING
        RETURN "animal"
    END FUNCTION
END CLASS

CLASS Scale
    PRIVATE factor AS INTEGER = 2

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC STATIC FUNCTION Twice(on AS BOOLEAN, value AS INTEGER OR INT64) AS INTEGER OR INT64
        IF on AND value IS INTEGER THEN
            RETURN value + value
        END IF
        IF on AND value IS INT64 THEN
            RETURN value + value
        END IF
        RETURN value
    END FUNCTION

    PUBLIC FUNCTION Grow(on AS BOOLEAN, value AS INTEGER OR FLOAT) AS STRING
        IF on AND value IS FLOAT AND value > 1.0 THEN
            RETURN "large"
        END IF
        IF on AND value IS INTEGER THEN
            RETURN (value * SELF.factor) AS STRING
        END IF
        RETURN "other"
    END FUNCTION
END CLASS

FUNCTION Missing(on AS BOOLEAN, value AS INTEGER OR NULL) AS STRING
    IF on AND value IS INTEGER THEN
        RETURN value AS STRING
    END IF
    IF value IS NULL THEN
        RETURN "NULL"
    END IF
    RETURN "off"
END FUNCTION

FUNCTION Gap(on AS BOOLEAN, value AS FLOAT OR NA) AS STRING
    IF on AND value IS FLOAT THEN
        RETURN value AS STRING
    END IF
    IF value IS NA THEN
        RETURN "NA"
    END IF
    RETURN "off"
END FUNCTION

FUNCTION Who(on AS BOOLEAN, value AS Animal OR Error) AS STRING
    IF on AND value IS Error THEN
        RETURN value.Message
    END IF
    IF on AND value IS Animal THEN
        RETURN value.Name()
    END IF
    RETURN "off"
END FUNCTION

FUNCTION Start() AS VOID
    LET wide AS INT64 = 5000000000
    LET scale AS Scale = NEW Scale()
    PRINT Scale.Twice(TRUE, wide), Scale.Twice(TRUE, 4), Scale.Twice(FALSE, wide)
    PRINT scale.Grow(TRUE, 1.5), scale.Grow(TRUE, 0.5), scale.Grow(TRUE, 21), scale.Grow(FALSE, 21)
    PRINT Missing(TRUE, 5), Missing(TRUE, NULL), Missing(FALSE, 5)
    PRINT Gap(TRUE, 0.5), Gap(TRUE, NA), Gap(FALSE, 0.5)
    PRINT Who(TRUE, NEW Animal()), Who(TRUE, NEW Error("Test", 1, "Who", "failed", "asked"))
END FUNCTION
"#,
        "10000000000 8 5000000000\n\
         large other 42 other\n\
         5 NULL off\n\
         0.5 NA off\n\
         animal failed\n",
    );
}

/// Each kind of parameter that a method does not read, beside one it reads.
const UNREAD: [(&str, &str, &str, &str, &str); 8] = [
    ("FLOAT", "2.5", "INTEGER", "7", "7"),
    ("FLOAT32", "single", "INT64", "wide", "5000000000"),
    ("FLOAT OR NA", "2.5", "FLOAT", "1.5", "1.5"),
    ("INTEGER OR STRING", "3", "INTEGER", "7", "7"),
    ("INTEGER[2]", "pair", "INTEGER", "7", "7"),
    ("STRING[]", "names", "STRING", "\"text\"", "text"),
    ("Error OR INTEGER", "3", "FLOAT", "1.5", "1.5"),
    ("STRING", "\"skipped\"", "BOOLEAN", "TRUE", "TRUE"),
];

/// A method reached through an `INTERFACE` or a base class has no call that names
/// it, so only its declaration gives the type of a parameter it does not read.
#[test]
fn a_parameter_the_method_does_not_read_leaves_the_others_in_place() {
    let (mut members, mut plain, mut derived) = (String::new(), String::new(), String::new());
    let (mut calls, mut expected) = (String::new(), String::new());
    for (index, (skipped, given, read, value, prints)) in UNREAD.into_iter().enumerate() {
        let signature =
            format!("FUNCTION Take{index}(skipped AS {skipped}, value AS {read}) AS VOID");
        writeln!(members, "    {signature}").expect("a string");
        for (methods, keyword, label) in
            [(&mut plain, "", "base"), (&mut derived, "OVERRIDE ", "sub")]
        {
            write!(
                methods,
                "    PUBLIC {keyword}{signature}\n        PRINT \"{label}{index}\", value\n    END FUNCTION\n"
            )
            .expect("a string");
        }
        writeln!(calls, "    taker.Take{index}({given}, {value})").expect("a string");
        writeln!(expected, "LABEL{index} {prints}").expect("a string");
    }
    let run = |name: &str, declared: &str| {
        format!(
            "FUNCTION {name}(taker AS {declared}) AS VOID
    LET wide AS INT64 = 5000000000
    LET single AS FLOAT32 = 0.5
    LET pair AS INTEGER[2] = [1, 2]
    LET names AS STRING[2] = [\"a\", \"b\"]
{calls}END FUNCTION
"
        )
    };
    let program = format!(
        "INTERFACE Taker
{members}END INTERFACE

CLASS Base IMPLEMENTS Taker
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
{plain}END CLASS

CLASS Sub EXTENDS Base IMPLEMENTS Taker
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
{derived}END CLASS

{}
{}
FUNCTION Start() AS VOID
    ByInterface(NEW Base())
    ByInterface(NEW Sub())
    ByBase(NEW Sub())
END FUNCTION
",
        run("ByInterface", "Taker"),
        run("ByBase", "Base"),
    );
    let of = |label: &str| expected.replace("LABEL", label);
    assert_all_print(
        "unread-parameters",
        &program,
        &format!("{}{}{}", of("base"), of("sub"), of("sub")),
    );
}
