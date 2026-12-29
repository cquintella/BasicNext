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

const FN_FIELD_LIB: &str = r"EXPORT FUNCTION Quad(x AS INTEGER) AS INTEGER
    RETURN x * 4
END FUNCTION

EXPORT CLASS RemoteWorker
    PUBLIC work AS FUNCTION(INTEGER) AS INTEGER = Quad
    PUBLIC STATIC hook AS FUNCTION(INTEGER) AS INTEGER = Quad

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION Speak(x AS INTEGER) AS INTEGER
        RETURN x + 1
    END FUNCTION
END CLASS
";

const FN_FIELD_PROGRAM: &str = r#"IMPORT FnFieldLib AS Lib

FUNCTION Twice(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION

FUNCTION Thrice(x AS INTEGER) AS INTEGER
    RETURN x * 3
END FUNCTION

FUNCTION Say(prefix AS STRING, n AS INTEGER OR NULL) AS VOID
    IF n IS INTEGER THEN
        PRINT prefix, n
    ELSE
        PRINT prefix, "null"
    END IF
END FUNCTION

FUNCTION Apply(f AS FUNCTION(INTEGER) AS INTEGER, v AS INTEGER) AS INTEGER
    RETURN f(v)
END FUNCTION

STRUCT Ops
    work AS FUNCTION(INTEGER) AS INTEGER = Twice
END STRUCT

STRUCT Outer
    ops AS Ops
END STRUCT

CLASS Base
    PUBLIC work AS FUNCTION(INTEGER) AS INTEGER = Twice
    PUBLIC notify AS FUNCTION(STRING, INTEGER OR NULL) AS VOID = Say
    PUBLIC STATIC hook AS FUNCTION(INTEGER) AS INTEGER = Twice

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION MethodDoubled(x AS INTEGER) AS INTEGER
        RETURN SELF.work(x) + 1
    END FUNCTION
END CLASS

CLASS Sub EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

CLASS LocalRemoteSub EXTENDS Lib.RemoteWorker
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET b AS Base = NEW Base()
    LET f AS FUNCTION(INTEGER) AS INTEGER = b.work
    PRINT f(4), b.work(4), Apply(b.work, 5), b.MethodDoubled(3)
    b.notify("msg", 7)
    b.notify("msg", NULL)
    b.work = Thrice
    PRINT b.work(4)

    LET sub AS Sub = NEW Sub()
    LET sf AS FUNCTION(INTEGER) AS INTEGER = sub.work
    PRINT sf(6), sub.work(6)
    sub.work = Thrice
    PRINT sub.work(6)

    LET ops AS Ops
    LET ofn AS FUNCTION(INTEGER) AS INTEGER = ops.work
    PRINT ofn(5), ops.work(5)
    ops.work = Thrice
    PRINT ops.work(5)

    LET outer AS Outer
    PRINT outer.ops.work(8)
    outer.ops.work = Thrice
    PRINT outer.ops.work(8)

    LET sh AS FUNCTION(INTEGER) AS INTEGER = Base.hook
    PRINT sh(3), Base.hook(3), Sub.hook(3)
    Base.hook = Thrice
    PRINT Base.hook(3), Sub.hook(3)

    LET rw AS Lib.RemoteWorker = NEW Lib.RemoteWorker()
    LET lr AS LocalRemoteSub = NEW LocalRemoteSub()
    PRINT rw.work(2), lr.work(2), Lib.RemoteWorker.hook(2), LocalRemoteSub.hook(2)
END FUNCTION
"#;

const FN_FIELD_EXPECTED: &str = "\
8 8 10 7
msg 7
msg null
12
12 12
18
10 10
15
16
24
6 6 6
9 9
8 8 8 8
";

const FN_FIELD_REJECT_CASES: &[(&str, &str, &str, &str)] = &[
    (
        "wrong-arg-type",
        r#"
FUNCTION Twice(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION
CLASS All
    PUBLIC work AS FUNCTION(INTEGER) AS INTEGER = Twice
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET all AS All = NEW All()
    PRINT all.work("bad")
END FUNCTION
"#,
        "TYPE_MISMATCH",
        "STRING",
    ),
    (
        "wrong-arity-struct-field",
        r"
FUNCTION Twice(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION
STRUCT Ops
    work AS FUNCTION(INTEGER) AS INTEGER = Twice
END STRUCT
FUNCTION Start() AS VOID
    LET ops AS Ops
    PRINT ops.work(1, 2)
END FUNCTION
",
        "TYPE_MISMATCH",
        "argument",
    ),
    (
        "incompatible-reassignment",
        r"
FUNCTION Twice(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION
FUNCTION Bad(s AS STRING) AS INTEGER
    RETURN LEN(s)
END FUNCTION
CLASS All
    PUBLIC work AS FUNCTION(INTEGER) AS INTEGER = Twice
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET all AS All = NEW All()
    all.work = Bad
END FUNCTION
",
        "TYPE_MISMATCH",
        "FUNCTION",
    ),
    (
        "missing-initializer-struct",
        r"
STRUCT Ops
    work AS FUNCTION(INTEGER) AS INTEGER
END STRUCT
FUNCTION Start() AS VOID
    LET ops AS Ops
    PRINT ops.work(1)
END FUNCTION
",
        "TYPE_MISMATCH",
        "initializer",
    ),
    (
        "instance-method-as-value",
        r"
CLASS All
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Run(x AS INTEGER) AS INTEGER
        RETURN x + 1
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET all AS All = NEW All()
    LET f AS FUNCTION(INTEGER) AS INTEGER = all.Run
    PRINT f(1)
END FUNCTION
",
        "TYPE_MISMATCH",
        "Run",
    ),
    (
        "self-method-as-value",
        r"
CLASS All
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Run(x AS INTEGER) AS INTEGER
        RETURN x + 1
    END FUNCTION
    PUBLIC FUNCTION Bad() AS INTEGER
        LET f AS FUNCTION(INTEGER) AS INTEGER = SELF.Run
        RETURN f(1)
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "TYPE_MISMATCH",
        "Run",
    ),
    (
        "interface-method-as-value",
        r"
INTERFACE Runner
    FUNCTION Run(x AS INTEGER) AS INTEGER
END INTERFACE
CLASS Impl IMPLEMENTS Runner
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Run(x AS INTEGER) AS INTEGER
        RETURN x + 1
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET r AS Runner = NEW Impl()
    LET f AS FUNCTION(INTEGER) AS INTEGER = r.Run
    PRINT f(1)
END FUNCTION
",
        "TYPE_MISMATCH",
        "Run",
    ),
    (
        "super-method-as-value",
        r"
CLASS Base
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Run(x AS INTEGER) AS INTEGER
        RETURN x + 1
    END FUNCTION
END CLASS
CLASS Child EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
    PUBLIC FUNCTION Bad() AS INTEGER
        LET f AS FUNCTION(INTEGER) AS INTEGER = SUPER.Run
        RETURN f(1)
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "INVALID_SUPER",
        "SUPER",
    ),
    (
        "super-function-field-call",
        r"
FUNCTION Inc(x AS INTEGER) AS INTEGER
    RETURN x + 1
END FUNCTION
CLASS Base
    PUBLIC cb AS FUNCTION(INTEGER) AS INTEGER = Inc
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
CLASS Child EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
    PUBLIC FUNCTION Bad() AS INTEGER
        RETURN SUPER.cb(1)
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "INVALID_SUPER",
        "cb",
    ),
    (
        "imported-method-as-value",
        r"
IMPORT FnFieldLib AS Lib
FUNCTION Start() AS VOID
    LET rw AS Lib.RemoteWorker = NEW Lib.RemoteWorker()
    LET f AS FUNCTION(INTEGER) AS INTEGER = rw.Speak
    PRINT f(1)
END FUNCTION
",
        "TYPE_MISMATCH",
        "Speak",
    ),
    (
        "host-method-as-value",
        r"
FUNCTION Start() AS VOID
    LET f AS FUNCTION() AS VOID = HOST.Console.Beep
    f()
END FUNCTION
",
        "TYPE_MISMATCH",
        "Beep",
    ),
];

#[test]
fn function_typed_field_runs_identically_in_three_modes() {
    let directory = TestDir::new("function-typed-field-ok").expect("a directory");
    fs::write(directory.join("FnFieldLib.bn"), FN_FIELD_LIB).expect("write FnFieldLib.bn");
    let source = directory.join("main.bn");
    fs::write(&source, FN_FIELD_PROGRAM).expect("write main.bn");
    let same = |how: &str, command: &mut Command| {
        let output = run(command, None, TOOL_TIMEOUT).expect("run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, FN_FIELD_EXPECTED, "{how}");
    };
    same("bni", bni().arg("run").arg(&source));
    for (index, options) in [&[][..], &["--dynamic-libraries"]].iter().enumerate() {
        let program = directory.join(format!("main_{index}{}", std::env::consts::EXE_SUFFIX));
        let mut build = bnc();
        build.args(*options).arg(&source).arg("-o").arg(&program);
        let output = run(&mut build, None, TOOL_TIMEOUT).expect("bnc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "bnc {options:?}: {stderr}");
        same(&format!("bnc {options:?}"), &mut Command::new(&program));
    }
}

#[test]
fn function_typed_field_rejects_bad_calls_and_missing_initializers() {
    for (label, source, expected_code, expected_blamed) in FN_FIELD_REJECT_CASES {
        let directory = TestDir::new(&format!("fn-field-reject-{label}")).expect("a directory");
        fs::write(directory.join("FnFieldLib.bn"), FN_FIELD_LIB).expect("write FnFieldLib.bn");
        let main = directory.join("main.bn");
        fs::write(&main, source).expect("write main.bn");

        let check = run(bni().arg("check").arg(&main), None, TOOL_TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check unexpectedly accepted invalid program"
        );
        let check_err = format!(
            "{}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            check_err.contains(expected_code) && check_err.contains(expected_blamed),
            "case {label}: bni check expected {expected_code} blaming {expected_blamed}, got:\n{check_err}"
        );

        let binary = directory.join(format!("reject_{label}{}", std::env::consts::EXE_SUFFIX));
        let compile =
            run(bnc().arg(&main).arg("-o").arg(&binary), None, TOOL_TIMEOUT).expect("bnc");
        assert!(
            !compile.status.success(),
            "case {label}: bnc unexpectedly accepted invalid program"
        );
        let compile_err = format!(
            "{}{}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )
        .replace("\r\n", "\n");
        assert_eq!(
            compile_err, check_err,
            "case {label}: bnc and bni check diagnostics must match"
        );
    }
}
