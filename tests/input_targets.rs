// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `INPUT` reads into any assignment target, and its prompt is any expression
//! (0.7.ebnf, `input-statement`; 0.7.md, "`INPUT` and `SIZEOF`"). `bni` and
//! `bnc` do the same.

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

use std::io::Write as _;
use std::process::{Command, Output, Stdio};

use support::{TestDir, bnc, bni};

/// Runs `command` with `text` on its standard input.
fn answer(command: &mut Command, text: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the program");
    let mut input = child.stdin.take().expect("its standard input");
    input.write_all(text.as_bytes()).expect("write the lines");
    drop(input);
    child.wait_with_output().expect("wait for the program")
}

#[test]
fn input_reads_into_any_assignment_target() {
    let folder = TestDir::new("input-targets").expect("a folder");
    let source = folder.join("main.bn");
    let program = r#"FUNCTION Join(a AS STRING, b AS STRING) AS STRING
    RETURN a + b
END FUNCTION
STRUCT Pair
    text AS STRING = ""
END STRUCT
CLASS Form
    PUBLIC name AS STRING = ""
    PUBLIC lines AS STRING[2] = ["", ""]
    PUBLIC pair AS Pair
    PUBLIC STATIC last AS STRING = ""
    PUBLIC FUNCTION CONSTRUCTOR()
        INPUT SELF.name
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET form AS Form = NEW Form()
    LET words AS STRING[2] = ["", ""]
    LET grid AS STRING[2][2] = [["", ""], ["", ""]]
    INPUT words[1]
    INPUT form.lines[0]
    INPUT form.pair.text
    INPUT Form.last
    INPUT Join("a", "b") + [": ", "; "][0], grid[1][0]
    PRINT form.name, words[1], form.lines[0], form.pair.text, Form.last, grid[1][0]
END FUNCTION
"#;
    std::fs::write(&source, program).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc().arg(&source).arg("-o").arg(&artifact).output();
    let built = built.expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let lines = "Ana\nword\nline\n4\nend\n21\n";
    for (backend, output) in [
        ("bni", answer(bni().arg("run").arg(&source), lines)),
        ("bnc", answer(&mut Command::new(&artifact), lines)),
    ] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            "ab: Ana word line 4 end 21\n",
            "{backend}: {output:?}"
        );
    }
}

#[test]
fn input_without_a_target_is_a_syntax_error() {
    let folder = TestDir::new("input-refused").expect("a folder");
    let source = folder.join("main.bn");
    for statement in ["INPUT", "INPUT \"a\",", "INPUT 5", "INPUT \"a\", 5"] {
        std::fs::write(
            &source,
            format!("FUNCTION Start() AS VOID\n    {statement}\nEND FUNCTION\n"),
        )
        .expect("write the program");
        let checked = bni().arg("check").arg(&source).output().expect("run bni");
        let text = String::from_utf8_lossy(&checked.stderr);
        assert!(!checked.status.success(), "accepted: {statement}");
        assert!(text.contains("E0101"), "{statement}: {text}");
    }
}

/// The line goes to any place or use, and the end of input with it.
#[test]
fn a_line_or_the_end_of_input_goes_anywhere_a_value_goes() {
    let folder = TestDir::new("input-uses").expect("a folder");
    let source = folder.join("main.bn");
    std::fs::write(&source, USES).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc().arg(&source).arg("-o").arg(&artifact).output();
    let built = built.expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let lines = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
    for (backend, output) in [
        ("bni", answer(bni().arg("run").arg(&source), lines)),
        ("bnc", answer(&mut Command::new(&artifact), lines)),
    ] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            READ,
            "{backend}: {output:?}"
        );
    }
}

const USES: &str = r#"CLASS Form
    PUBLIC maybe AS STRING OR EOF = EOF
    PUBLIC all AS STRING OR EOF OR NULL = NULL
    PUBLIC STATIC last AS STRING OR EOF = EOF
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Show(what AS STRING, x AS STRING OR EOF) AS VOID
    IF x IS STRING THEN
        PRINT what, x
    ELSE
        PRINT what, "end"
    END IF
END FUNCTION
FUNCTION Read() AS STRING OR EOF
    RETURN INPUT()
END FUNCTION
FUNCTION Start() AS VOID
    LET form AS Form = NEW Form()
    FOR i = 1 TO 2
        INPUT form.maybe
        Show("field", form.maybe)
        INPUT Form.last
        Show("static", Form.last)
        Show("argument", INPUT())
        Show("result", Read())
        form.maybe = INPUT()
        Show("assigned", form.maybe)
        form.all = INPUT()
        IF form.all IS STRING AS t THEN PRINT "three", t
        IF form.all IS EOF THEN PRINT "three end"
        LET same AS BOOLEAN = INPUT() IS EOF
        PRINT same
        LET text AS STRING = "old"
        INPUT text
        PRINT "[" + text + "]"
        INPUT "again? ", text
        PRINT text
    END FOR
END FUNCTION
"#;

const READ: &str = "field a\nstatic b\nargument c\nresult d\nassigned e\nthree f\nFALSE\n[h]\nagain? i\nfield j\nstatic end\nargument end\nresult end\nassigned end\nthree end\nTRUE\n[]\nagain? \n";
