// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `value IS NOT T` is `NOT (value IS T)`: the same value, the same narrowing
//! and the same places for `AS name` (0.7.md, "`IS NOT`"). `bni` and `bnc`
//! print the same.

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

/// `main.bn` and, beside it, `Lib.bn`, a module with a class `Node`.
const LIBRARY: &str = "EXPORT CLASS Node\n    PUBLIC FUNCTION CONSTRUCTOR()\n    \
     END FUNCTION\nEND CLASS\n";

fn prints(source: &str, expected: &str) {
    let folder = TestDir::new("is-not").expect("a folder");
    let program = folder.join("main.bn");
    std::fs::write(&program, source).expect("write the program");
    std::fs::write(folder.join("Lib.bn"), LIBRARY).expect("write the library");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let ran: [(&str, Output); 2] = [
        (
            "bni",
            bni().arg("run").arg(&program).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run the program"),
        ),
    ];
    for (backend, output) in ran {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected.trim_start(),
            "{backend}: {output:?}"
        );
        assert!(output.status.success(), "{backend}: {output:?}");
        assert!(output.stderr.is_empty(), "{backend}: {output:?}");
    }
}

/// `bni check` and `bnc` refuse the program with `code`.
fn refused(body: &str, code: &str) {
    let folder = TestDir::new("is-not-refused").expect("a folder");
    let program = folder.join("main.bn");
    let source = format!(
        "FUNCTION Start() AS VOID\n    LET x AS INTEGER OR NULL = 1\n{body}\nEND FUNCTION\n"
    );
    std::fs::write(&program, source).expect("write the program");
    let artifact = folder.join("program.out");
    let checked = bni().arg("check").arg(&program).output().expect("run bni");
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    for (command, output) in [("bni check", checked), ("bnc", built)] {
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{command} accepts:\n{body}");
        assert!(text.contains(code), "{command}: {text}\n{body}");
    }
}

/// Each line prints `x IS NOT T` and `NOT (x IS T)`.
#[test]
fn every_test_has_its_negation() {
    prints(
        r#"FUNCTION Read(at AS INTEGER) AS INTEGER OR STRING OR NULL OR Error
    IF at = 0 THEN RETURN 1
    IF at = 1 THEN RETURN "text"
    IF at = 2 THEN RETURN NULL
    RETURN NEW Error("D", 5, "op", "why", "cause")
END FUNCTION

FUNCTION Start() AS VOID
    FOR at = 0 TO 3
        LET x AS INTEGER OR STRING OR NULL OR Error = Read(at)
        PRINT x IS NOT INTEGER, NOT (x IS INTEGER), x IS NOT STRING, x IS NOT NULL, x IS NOT Error
    END FOR
    LET cell AS INTEGER OR NA = NA
    PRINT cell IS NOT NA, NOT (cell IS NA)
    LET line AS STRING OR EOF = EOF
    PRINT line IS NOT EOF, NOT (line IS EOF)
    LET zero AS FLOAT = 0.0
    LET one AS FLOAT = 1.0
    PRINT zero / zero IS NOT NAN, one / zero IS NOT INF, -one / zero IS NOT -INF
    PRINT one IS NOT NAN, one IS NOT INF, one IS NOT -INF
END FUNCTION
"#,
        "
FALSE FALSE TRUE TRUE TRUE
TRUE TRUE FALSE TRUE TRUE
TRUE TRUE TRUE FALSE TRUE
TRUE TRUE TRUE TRUE FALSE
FALSE FALSE
FALSE FALSE
FALSE FALSE FALSE
TRUE TRUE TRUE
",
    );
}

#[test]
fn a_class_of_another_module_is_tested_by_its_module() {
    prints(
        r"IMPORT Lib AS Lib

FUNCTION Start() AS VOID
    LET node AS Lib.Node OR NULL = NEW Lib.Node()
    PRINT node IS NOT Lib.Node, node IS NOT NULL
END FUNCTION
",
        "FALSE TRUE\n",
    );
}

#[test]
fn it_narrows_as_the_negated_test() {
    prints(
        r#"FUNCTION Twice(x AS INTEGER OR NULL) AS INTEGER
    IF x IS NOT INTEGER THEN RETURN -1
    RETURN x * 2
END FUNCTION

FUNCTION Next(x AS INTEGER) AS INTEGER OR NULL
    IF x > 2 THEN RETURN NULL
    RETURN x + 1
END FUNCTION

FUNCTION Start() AS VOID
    LET x AS INTEGER OR NULL = 1
    IF x IS NOT NULL THEN PRINT x + 1
    IF x IS NOT NULL AND x + 1 = 2 THEN PRINT "and"
    IF x IS NULL OR x + 1 = 3 THEN PRINT "no" ELSE PRINT "or"
    PRINT Twice(4), Twice(NULL)
    WHILE x IS NOT NULL
        PRINT "turn", x + 0
        x = Next(x)
    END WHILE
    IF x IS NOT NULL THEN
        PRINT "no"
    ELSE
        PRINT x IS NULL
    END IF
END FUNCTION
"#,
        "
2
and
or
8 -1
turn 1
turn 2
turn 3
TRUE
",
    );
}

#[test]
fn a_named_value_has_the_places_of_the_negated_test() {
    prints(
        r#"FUNCTION Read(at AS INTEGER) AS INTEGER OR NULL
    IF at = 0 THEN RETURN NULL
    RETURN at
END FUNCTION

FUNCTION Value(at AS INTEGER) AS INTEGER
    IF Read(at) IS NOT INTEGER AS value THEN RETURN -1
    RETURN value + 1
END FUNCTION

FUNCTION Start() AS VOID
    PRINT Value(0), Value(5)
    IF Read(7) IS NOT INTEGER AS value OR value < 0 THEN
        PRINT "none"
    ELSE
        PRINT value
    END IF
    PRINT (Read(1) IS NOT INTEGER) AS STRING
END FUNCTION
"#,
        "
-1 6
7
FALSE
",
    );
}

#[test]
fn what_is_not_the_two_words_is_refused() {
    for (body, code) in [
        ("    PRINT x NOT IS INTEGER", "Syntax error"),
        ("    PRINT NOT x IS INTEGER", "TYPE_MISMATCH"),
        ("    PRINT x IS NOT STRING", "INVALID_ALTERNATIVE_USE"),
        ("    PRINT x IS NOT NOT NULL", "INVALID_ALTERNATIVE_USE"),
        (
            "    IF x IS NOT INTEGER AS value THEN\n        PRINT value\n    ELSE\n        PRINT 1\n    END IF",
            "NAME_NOT_FOUND",
        ),
        (
            "    IF x IS NOT INTEGER AS value THEN PRINT 1",
            "INVALID_ALTERNATIVE_USE",
        ),
    ] {
        refused(body, code);
    }
}
