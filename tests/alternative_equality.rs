// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `=` and `<>` of alternative types (0.7.md, "`NULL`, `NA`, `EOF`"): two values
//! are equal when they hold the same member with equal values, also inside a
//! `STRUCT`. The interpreter and both builds of the compiler print the same.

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

/// An alternative type, two values, and whether they are equal.
const PAIRS: [(&str, &str, &str, bool); 33] = [
    ("INTEGER OR STRING", "1", "1", true),
    ("INTEGER OR STRING", "1", "2", false),
    ("INTEGER OR STRING", "1", "\"1\"", false),
    ("INTEGER OR STRING", "\"x\"", "\"x\"", true),
    ("INTEGER OR INT64", "1", "wide", false),
    ("INTEGER OR INT64", "wide", "wide", true),
    ("INTEGER OR FLOAT", "1", "1.0", false),
    ("FLOAT32 OR FLOAT", "single", "0.5", false),
    ("INTEGER OR NULL", "0", "NULL", false),
    ("INTEGER OR NULL", "NULL", "NULL", true),
    ("BOOLEAN OR NULL", "FALSE", "NULL", false),
    ("BOOLEAN OR NULL", "TRUE", "TRUE", true),
    ("STRING OR NULL", "\"\"", "NULL", false),
    ("STRING OR NULL", "\"a\"", "\"a\"", true),
    ("FLOAT OR NA", "0.0", "NA", false),
    ("FLOAT OR NA", "NA", "NA", true),
    ("FLOAT OR NA", "0.0", "-0.0", true),
    ("FLOAT OR NA", "NAN", "NAN", false),
    ("DATE OR NULL", "NULL", "NULL", true),
    ("STRING OR EOF", "\"EOF\"", "EOF", false),
    ("STRING OR EOF", "EOF", "EOF", true),
    ("INTEGER OR Error", "failure", "again", true),
    ("INTEGER OR Error", "failure", "other", false),
    ("INTEGER OR Error", "1", "failure", false),
    ("STRING OR Error", "\"message\"", "failure", false),
    ("Error OR NULL", "failure", "other", false),
    ("INTEGER[2] OR NULL", "[1, 2]", "[1, 2]", true),
    ("INTEGER[2] OR NULL", "[1, 2]", "[1, 3]", false),
    ("INTEGER[2] OR NULL", "[1, 2]", "NULL", false),
    ("Point OR NULL", "here", "there", true),
    ("Point OR NULL", "here", "away", false),
    ("Node OR NULL", "node", "node", true),
    ("Node OR INTEGER OR NULL", "node", "twin", false),
];

#[test]
fn two_values_are_equal_when_they_hold_the_same_member_with_equal_values() {
    let (mut functions, mut calls, mut expected) = (String::new(), String::new(), String::new());
    for (index, (ty, left, right, equal)) in PAIRS.into_iter().enumerate() {
        write!(
            functions,
            "FUNCTION One{index}(value AS {ty}) AS {ty}
    RETURN value
END FUNCTION

FUNCTION Show{index}(left AS {ty}, right AS {ty}) AS VOID
    PRINT {index}, left = right, right = left, left <> right
END FUNCTION

"
        )
        .expect("a string");
        // How a function returns a vector or a STRUCT in an alternative is not
        // what this test is about.
        let returned = !ty.starts_with("INTEGER[") && !ty.starts_with("Point");
        writeln!(calls, "    Show{index}({left}, {right})").expect("a string");
        let shown = |value: bool| if value { "TRUE" } else { "FALSE" };
        let (yes, no) = (shown(equal), shown(!equal));
        writeln!(expected, "{index} {yes} {yes} {no}").expect("a string");
        if returned {
            writeln!(calls, "    PRINT One{index}({left}) = One{index}({right})")
                .expect("a string");
            writeln!(expected, "{yes}").expect("a string");
        }
    }
    let program = format!(
        r#"STRUCT Point
    x AS INTEGER = 0
    name AS STRING = "p"
END STRUCT

CLASS Node
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

{functions}FUNCTION Start() AS VOID
    LET wide AS INT64 = 1
    LET single AS FLOAT32 = 0.5
    LET failure AS Error = NEW Error("T", 1, "op", "message", "cause")
    LET again AS Error = NEW Error("T", 1, "op", "message", "cause")
    LET other AS Error = NEW Error("T", 1, "op", "another", "cause")
    LET here AS Point
    LET there AS Point
    LET away AS Point = [0, "q"]
    LET node AS Node = NEW Node()
    LET twin AS Node = NEW Node()
{calls}END FUNCTION
"#
    );
    assert_all_print("alternative-pairs", &program, &expected);
}

#[test]
fn a_value_of_a_member_a_narrower_type_and_an_error_compare() {
    assert_all_print(
        "alternative-mixed",
        r#"FUNCTION Member(a AS INTEGER OR INT64, b AS INTEGER) AS BOOLEAN
    RETURN a = b
END FUNCTION

FUNCTION Narrower(a AS STRING OR EOF OR NULL, b AS STRING OR EOF) AS BOOLEAN
    RETURN a = b
END FUNCTION

FUNCTION Failed(a AS INTEGER OR Error, b AS Error) AS BOOLEAN
    RETURN a = b
END FUNCTION

FUNCTION Start() AS VOID
    LET wide AS INT64 = 5
    LET number AS INTEGER = 5
    PRINT Member(wide, 5), Member(number, 5), wide = number
    PRINT Narrower("a", "a"), Narrower(EOF, EOF), Narrower(NULL, EOF), Narrower("EOF", EOF)
    LET first AS Error = NEW Error("T", 1, "op", "message", "cause")
    LET other AS Error = NEW Error("T", 1, "op", "another", "cause")
    PRINT first = first, first = other, first <> other
    PRINT Failed(first, first), Failed(first, other), Failed(1, first)
END FUNCTION
"#,
        "FALSE TRUE TRUE\nTRUE TRUE FALSE FALSE\nTRUE FALSE TRUE\nTRUE FALSE FALSE\n",
    );
}

#[test]
fn a_struct_compares_its_fields_of_alternative_types() {
    assert_all_print(
        "alternative-fields",
        r#"STRUCT Row
    wide AS INT64 = 5
    small AS FLOAT32 = 0.1
    many AS INTEGER[20]
    cell AS INTEGER[20] OR NULL = NULL
    value AS INTEGER OR STRING = 0
    failed AS Error OR NULL = NULL
END STRUCT

FUNCTION Start() AS VOID
    LET a AS Row
    LET b AS Row
    LET one AS INTEGER[20]
    one[19] = 1
    b.wide = 5
    b.small = 0.1
    PRINT a = b, a <> b
    b.value = "0"
    PRINT a = b
    b.value = 0
    a.cell = a.many
    PRINT a = b
    b.cell = b.many
    PRINT a = b
    b.cell = one
    PRINT a = b
    b.cell = b.many
    a.failed = NEW Error("T", 1, "op", "message", "cause")
    b.failed = NEW Error("T", 1, "op", "message", "cause")
    PRINT a = b
    b.failed = NEW Error("T", 1, "op", "another", "cause")
    PRINT a = b
END FUNCTION
"#,
        "TRUE FALSE\nFALSE\nFALSE\nTRUE\nFALSE\nTRUE\nFALSE\n",
    );
}

/// An alternative type, a value of it, a numeric literal, and whether they are
/// equal: the literal is the member it would be stored as.
const LITERALS: [(&str, &str, &str, bool); 14] = [
    ("INT64 OR NULL", "5", "5", true),
    ("INT64 OR NULL", "5", "6", false),
    ("INT64 OR NULL", "5", "2 * 3 - 1", true),
    ("INT64 OR NULL", "-5", "-5", true),
    ("INT64 OR NULL", "NULL", "5", false),
    ("INT64 OR NULL", "5000000000", "5000000000", true),
    ("BYTE OR STRING", "200", "200", true),
    ("BYTE OR STRING", "\"200\"", "200", false),
    ("FLOAT32 OR NULL", "0.1", "0.1", true),
    ("FLOAT32 OR NULL", "-0.1", "-0.1", true),
    ("FLOAT32 OR FLOAT", "0.1", "0.1", true),
    ("INTEGER OR INT64", "5", "5", true),
    ("INTEGER OR INT64", "wide", "5", false),
    ("INTEGER OR FLOAT", "1", "1.0", false),
];

#[test]
fn a_numeric_literal_compares_as_the_member_it_takes() {
    let (mut functions, mut calls, mut expected) = (String::new(), String::new(), String::new());
    for (index, (ty, value, literal, equal)) in LITERALS.into_iter().enumerate() {
        write!(
            functions,
            "FUNCTION Show{index}(value AS {ty}) AS VOID
    PRINT {index}, value = {literal}, {literal} = value, value <> {literal}
END FUNCTION

"
        )
        .expect("a string");
        writeln!(calls, "    Show{index}({value})").expect("a string");
        let shown = |value: bool| if value { "TRUE" } else { "FALSE" };
        let (yes, no) = (shown(equal), shown(!equal));
        writeln!(expected, "{index} {yes} {yes} {no}").expect("a string");
    }
    let program = format!(
        "{functions}FUNCTION Start() AS VOID\n    LET wide AS INT64 = 5\n{calls}END FUNCTION\n"
    );
    assert_all_print("alternative-literals", &program, &expected);
}

#[test]
fn function_returns_alternative() {
    assert_all_print(
        "function-return-alternative",
        r#"FUNCTION Pick(number AS INTEGER) AS INTEGER OR NULL
    IF number = 0 THEN
        RETURN NULL
    END IF
    RETURN number
END FUNCTION

FUNCTION Pass(callback AS FUNCTION(INTEGER) AS INTEGER OR NULL) AS FUNCTION(INTEGER) AS INTEGER OR NULL
    RETURN callback
END FUNCTION

FUNCTION Start() AS VOID
    LET choose AS FUNCTION(INTEGER) AS INTEGER OR NULL = Pass(Pick)
    PRINT choose(0) IS NULL, choose(42)
END FUNCTION
"#,
        "TRUE 42\n",
    );
}

#[test]
fn optional_function_values() {
    assert_all_print(
        "optional-function-values",
        r#"FUNCTION Next(number AS INTEGER) AS INTEGER
    RETURN number + 1
END FUNCTION

FUNCTION Select(present AS BOOLEAN) AS (FUNCTION(INTEGER) AS INTEGER) OR NULL
    IF present THEN
        RETURN Next
    END IF
    RETURN NULL
END FUNCTION

FUNCTION Apply(callback AS (FUNCTION(INTEGER) AS INTEGER) OR NULL) AS INTEGER
    IF callback IS NULL THEN
        RETURN -1
    ELSE
        RETURN callback(41)
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    LET callback AS (FUNCTION(INTEGER) AS INTEGER) OR NULL = Select(FALSE)
    PRINT callback IS NULL, Apply(callback)
    callback = Select(TRUE)
    LET next AS FUNCTION(INTEGER) AS INTEGER = Next
    PRINT callback <> NULL, callback = next, Apply(callback)
    LET wider AS STRING OR (FUNCTION(INTEGER) AS INTEGER) OR NULL = callback
    PRINT wider = next
    wider = "text"
    PRINT wider = next
END FUNCTION
"#,
        "TRUE -1\nTRUE TRUE 42\nTRUE\nFALSE\n",
    );
}

#[test]
fn optional_function_values_with_distinct_signatures() {
    assert_all_print(
        "distinct-function-signatures",
        r#"FUNCTION Number(value AS INTEGER) AS INTEGER
    RETURN value
END FUNCTION

FUNCTION Flag(value AS BOOLEAN) AS INTEGER
    IF value THEN
        RETURN 1
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    LET number AS FUNCTION(INTEGER) AS INTEGER = Number
    LET flag AS FUNCTION(BOOLEAN) AS INTEGER = Flag
    LET chosen AS (FUNCTION(INTEGER) AS INTEGER) OR (FUNCTION(BOOLEAN) AS INTEGER) OR NULL = number
    PRINT chosen = number, chosen = flag
    chosen = flag
    PRINT chosen = number, chosen = flag
    chosen = NULL
    PRINT chosen IS NULL
END FUNCTION
"#,
        "TRUE FALSE\nFALSE TRUE\nTRUE\n",
    );
}

#[test]
fn function_return_diagnostics_distinguish_the_optional_binding() {
    let directory = TestDir::new("function-return-diagnostics").expect("a directory");
    let source = directory.join("main.bn");
    fs::write(
        &source,
        r#"FUNCTION Pick(number AS INTEGER) AS INTEGER OR NULL
    RETURN number
END FUNCTION

FUNCTION Start() AS VOID
    LET pick AS (FUNCTION(INTEGER) AS INTEGER) OR NULL = Pick
    PRINT pick IS NULL
END FUNCTION
"#,
    )
    .expect("the program");
    let mut interpreted = bni();
    interpreted.arg("check").arg(&source);
    let mut compiled = bnc();
    compiled
        .arg(&source)
        .arg("-o")
        .arg(directory.join("native"));
    for command in [&mut interpreted, &mut compiled] {
        let output = run(command, None, TOOL_TIMEOUT).expect("run");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{diagnostic}");
        assert!(
            diagnostic.contains("Expected (FUNCTION(INT32) AS INT32) OR NULL")
                && diagnostic.contains("found FUNCTION(INT32) AS INT32 OR NULL"),
            "{diagnostic}"
        );
    }
}
