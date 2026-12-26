// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A field may get its first value in the `CONSTRUCTOR` (0.7.md, "First value
//! in the constructor"). `bni` and `bnc` print the same and end with the same
//! status.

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

fn runs(source: &str, expected: &str, status: i32) {
    let folder = TestDir::new("field-initialization").expect("a folder");
    let program = folder.join("main.bn");
    std::fs::write(&program, source).expect("write the program");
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
        assert_eq!(output.status.code(), Some(status), "{backend}: {output:?}");
    }
}

const POINT: &str = "CLASS Point
    PUBLIC x AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(x AS INTEGER)
        SELF.x = x
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"~point\", SELF.x
    END FUNCTION
END CLASS
";

/// `bni check` and `bnc` refuse a class `Line` with the constructor `body`:
/// `code`, at the line of the program that holds `at`.
fn refused(body: &str, code: &str, at: &str) {
    let point = POINT.replace(
        "    PUBLIC x AS INTEGER\n",
        "    PUBLIC x AS INTEGER\n    PUBLIC name AS STRING = \"\"\n    PUBLIC pair AS INTEGER[2] = [1, 2]\n",
    );
    let source = format!(
        "{point}
CLASS Base
    PUBLIC size AS INTEGER = 1
    PUBLIC FUNCTION Show() AS VOID
        PRINT SELF.size
    END FUNCTION
END CLASS

CLASS Line EXTENDS Base
    PUBLIC first AS Point
    PUBLIC second AS Point
    PUBLIC count AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(flag AS BOOLEAN)
{body}
    END FUNCTION

    PUBLIC FUNCTION Own() AS INTEGER
        RETURN SELF.count
    END FUNCTION
END CLASS

FUNCTION Take(line AS Line) AS VOID
    PRINT line.count
END FUNCTION

FUNCTION Start() AS VOID
    LET line AS Line = NEW Line(TRUE)
END FUNCTION
"
    );
    let line = source
        .lines()
        .position(|line| line.contains(at))
        .map(|index| index + 1)
        .expect("the program holds the marked line");
    let folder = TestDir::new("field-initialization-refused").expect("a folder");
    let program = folder.join("main.bn");
    std::fs::write(&program, &source).expect("write the program");
    let checked = bni().arg("check").arg(&program).output().expect("run bni");
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(folder.join("program.out"))
        .output()
        .expect("run bnc");
    for (command, output) in [("bni check", checked), ("bnc", built)] {
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{command} accepts:\n{body}");
        assert!(text.contains(code), "{command}: {text}\n{body}");
        assert!(
            text.contains(&format!("main.bn:{line}:")),
            "{command}, line {line}: {text}\n{body}"
        );
    }
}

const BOTH: &str = "        SELF.first = NEW Point(1)\n        SELF.second = NEW Point(2)";

#[test]
fn the_constructor_gives_the_first_value() {
    runs(
        &format!(
            "{POINT}
CLASS Line
    PRIVATE first AS Point
    PRIVATE last AS Point OR NULL
    PUBLIC FUNCTION CONSTRUCTOR(x AS INTEGER)
        LET made AS Point = NEW Point(x)
        SELF.first = made
        PRINT SELF.first.x
        IF x > 1 THEN
            SELF.last = NEW Point(x + 1)
        ELSE
            SELF.last = NULL
        END IF
        SELF.Show()
        SELF.first = NEW Point(x * 10)
    END FUNCTION
    PUBLIC FUNCTION Show() AS VOID
        PRINT \"line\", SELF.first.x, SELF.last IS NULL
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET one AS Line = NEW Line(1)
    LET two AS Line = NEW Line(2)
    two.Show()
END FUNCTION
"
        ),
        "
1
line 1 TRUE
~point 1
2
line 2 FALSE
~point 2
line 20 FALSE
~point 3
~point 20
~point 10
",
        0,
    );
}

/// One field of each type without a default.
#[test]
fn every_type_without_a_default_can_wait() {
    runs(
        &format!(
            "{POINT}
INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE

CLASS Tag IMPLEMENTS Named
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN \"tag\"
    END FUNCTION
END CLASS

FUNCTION Twice(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION

CLASS All
    PUBLIC pair AS Point[2]
    PUBLIC named AS Named
    PUBLIC work AS FUNCTION(INTEGER) AS INTEGER
    PUBLIC text AS STRING OR NULL
    PUBLIC number AS FLOAT OR NA
    PUBLIC failed AS Error
    PUBLIC region AS POINTER TO INTEGER[]
    PUBLIC parent AS WEAK Point OR NULL
    PUBLIC FUNCTION CONSTRUCTOR(parent AS Point)
        SELF.pair = [NEW Point(1), NEW Point(2)]
        SELF.named = NEW Tag()
        SELF.work = Twice
        SELF.text = \"a\" + \"b\"
        SELF.number = 1.5
        SELF.failed = NEW Error(\"D\", 5, \"op\", \"why\", \"cause\")
        SELF.region = NEW INTEGER[3]
        SELF.parent = parent
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET parent AS Point = NEW Point(9)
    LET all AS All = NEW All(parent)
    PRINT all.pair[1].x, all.named.Name(), all.failed.Message, LEN(all.region)
    IF all.text IS STRING AS text THEN PRINT text
    IF all.number IS FLOAT AS number THEN PRINT number
    IF all.parent IS Point AS point THEN PRINT point.x
END FUNCTION
"
        ),
        "
2 tag why 3
ab
1.5
9
~point 1
~point 2
~point 9
",
        0,
    );
}

#[test]
fn the_paths_that_assign_every_field_are_accepted() {
    runs(
        "CLASS Box
    PUBLIC text AS STRING OR NULL
    PUBLIC FUNCTION CONSTRUCTOR(way AS INTEGER)
        IF way = 0 THEN
            SELF.text = \"if\"
            RETURN
        ELSE IF way = 1 THEN
            SELF.text = \"elseif\"
        ELSE IF way = 2 THEN
            REPEAT
                SELF.text = \"repeat\"
                IF way = 2 THEN EXIT REPEAT
            UNTIL SELF.text IS NULL
            END REPEAT
        ELSE IF way = 9 THEN
            STOP 3
        ELSE
            FOR i = 1 TO 2
                SELF.text = \"for\"
                PRINT SELF.text IS NULL
            END FOR
            SELF.text = \"after\"
        END IF
        PRINT \"way\", way
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    FOR way = 0 TO 3
        LET box AS Box = NEW Box(way)
        IF box.text IS STRING AS text THEN PRINT text
    END FOR
    LET last AS Box = NEW Box(9)
    PRINT \"no\"
END FUNCTION
",
        "
if
way 1
elseif
way 2
repeat
FALSE
FALSE
way 3
after
",
        3,
    );
}

#[test]
fn an_exit_with_a_missing_field_is_refused() {
    let code = "FIELD_NOT_INITIALIZED";
    for (body, at) in [
        ("        SELF.first = NEW Point(1)", "CONSTRUCTOR(flag"),
        (
            "        SELF.first = NEW Point(1)\n        IF flag THEN SELF.second = NEW Point(2)",
            "CONSTRUCTOR(flag",
        ),
        (
            "        SELF.first = NEW Point(1)\n        FOR i = 1 TO 2\n            SELF.second = NEW Point(i)\n        END FOR",
            "CONSTRUCTOR(flag",
        ),
        (
            "        SELF.first = NEW Point(1)\n        WHILE flag\n            SELF.second = NEW Point(2)\n        END WHILE",
            "CONSTRUCTOR(flag",
        ),
        (
            "        SELF.first = NEW Point(1)\n        REPEAT\n            IF flag THEN EXIT REPEAT\n            SELF.second = NEW Point(2)\n        UNTIL TRUE\n        END REPEAT",
            "CONSTRUCTOR(flag",
        ),
        (
            &format!("        IF flag THEN RETURN\n{BOTH}"),
            "IF flag THEN RETURN",
        ),
    ] {
        refused(body, code, at);
    }
}

#[test]
fn a_use_before_the_last_value_is_refused() {
    let code = "FIELD_NOT_INITIALIZED";
    for used in [
        "PRINT SELF.first.x",
        "LET copy AS Point = SELF.second",
        "SELF.first.x = 3",
        "PRINT SELF.Own()",
        "SELF.Show()",
        "Take(SELF)",
        "LET me AS Line = SELF",
    ] {
        refused(&format!("        {used}\n{BOTH}"), code, used);
    }
    let after_the_first =
        "        SELF.first = NEW Point(1)\n        Take(SELF)\n        SELF.second = NEW Point(2)";
    refused(after_the_first, code, "Take(SELF)");
}

#[test]
fn a_field_that_has_a_value_can_be_used_before_the_last() {
    runs(
        &format!(
            "{POINT}
CLASS Base
    PUBLIC size AS INTEGER = 4
END CLASS

CLASS Line EXTENDS Base
    PUBLIC first AS Point
    PUBLIC second AS Point
    PUBLIC count AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.count += 2
        SELF.size = SELF.size + SELF.count
        SELF.first = NEW Point(SELF.size)
        SELF.second = NEW Point(SELF.first.x + 1)
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET line AS Line = NEW Line()
    PRINT line.first.x, line.second.x
END FUNCTION
"
        ),
        "6 7\n~point 7\n~point 6\n",
        0,
    );
}

/// Without a `CONSTRUCTOR`, in a `STATIC` field and in a `STRUCT`, `=` stays
/// mandatory.
#[test]
fn what_no_constructor_assigns_still_needs_a_value() {
    for declaration in [
        "CLASS Line\n    PUBLIC first AS Point\nEND CLASS",
        "CLASS Line\n    PUBLIC STATIC first AS Point\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS",
        "STRUCT Line\n    first AS Point\nEND STRUCT",
    ] {
        let folder = TestDir::new("field-initialization-needs").expect("a folder");
        let program = folder.join("main.bn");
        let source = format!("{POINT}\n{declaration}\n\nFUNCTION Start() AS VOID\nEND FUNCTION\n");
        std::fs::write(&program, source).expect("write the program");
        let checked = bni().arg("check").arg(&program).output().expect("run bni");
        let text = String::from_utf8_lossy(&checked.stderr);
        assert!(text.contains("TYPE_MISMATCH"), "{text}\n{declaration}");
    }
}

/// The base stores `SELF`; `Ask` calls it while the subclass is built.
const STORED: &str = "CLASS Part
    PUBLIC name AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name
        Ask(name)
    END FUNCTION
END CLASS

CLASS Base
    PUBLIC STATIC known AS WEAK Base OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
        Base.known = SELF
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN \"base\"
    END FUNCTION
END CLASS

FUNCTION Ask(at AS STRING) AS VOID
    IF Base.known IS Base AS known THEN
        PRINT at, known.Name()
    END IF
END FUNCTION
";

#[test]
fn the_object_runs_as_its_base_until_the_last_field_has_a_value() {
    runs(
        &format!(
            "{STORED}
CLASS Derived EXTENDS Base
    PUBLIC first AS Part
    PUBLIC second AS Part
    PUBLIC FUNCTION CONSTRUCTOR()
        Ask(\"start\")
        SELF.first = NEW Part(\"one\")
        IF SELF.first.name = \"one\" THEN
            SELF.second = NEW Part(\"two\")
            Ask(\"then\")
        ELSE
            SELF.second = NEW Part(\"other\")
        END IF
        Ask(\"end\")
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Name() AS STRING
        RETURN \"derived \" + SELF.second.name
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET made AS Derived = NEW Derived()
    Ask(\"made\")
END FUNCTION
"
        ),
        "
start base
one base
two base
then derived two
end derived two
made derived two
",
        0,
    );
}

#[test]
fn field_initializers_run_on_the_object_of_the_base() {
    runs(
        &format!(
            "{STORED}
CLASS Derived EXTENDS Base
    PUBLIC part AS Part = NEW Part(\"part\")
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Name() AS STRING
        RETURN \"derived \" + SELF.part.name
    END FUNCTION
END CLASS

CLASS Last EXTENDS Derived
    PUBLIC more AS Part = NEW Part(\"more\")
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Name() AS STRING
        RETURN \"last \" + SELF.more.name
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET made AS Last = NEW Last()
    Ask(\"made\")
END FUNCTION
"
        ),
        "
part base
more derived part
made last more
",
        0,
    );
}

/// The same class of program, stopped at each point of the construction.
fn stopped(at: &str, expected: &str) {
    runs(
        &format!(
            "{POINT}
FUNCTION Reach(at AS STRING) AS INTEGER
    IF at = \"{at}\" THEN STOP 3
    PRINT at
    RETURN 1
END FUNCTION

CLASS Base
    PUBLIC own AS Point
    PUBLIC FUNCTION CONSTRUCTOR()
        LET a AS INTEGER = Reach(\"base start\")
        SELF.own = NEW Point(1)
        LET b AS INTEGER = Reach(\"base end\")
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"~base\", SELF.own.x
    END FUNCTION
END CLASS

CLASS Derived EXTENDS Base
    PUBLIC plain AS INTEGER = Reach(\"fields\")
    PUBLIC first AS Point
    PUBLIC second AS Point
    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.first = NEW Point(2)
        LET a AS INTEGER = Reach(\"middle\")
        SELF.second = NEW Point(3)
        LET b AS INTEGER = Reach(\"complete\")
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"~derived\", SELF.first.x, SELF.second.x
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET made AS Derived = NEW Derived()
END FUNCTION
"
        ),
        expected,
        3,
    );
}

#[test]
fn a_stop_releases_the_fields_that_have_a_value() {
    stopped("base start", "");
    stopped("base end", "base start\n~base 1\n~point 1\n");
    stopped("fields", "base start\nbase end\n~base 1\n~point 1\n");
    stopped(
        "middle",
        "base start\nbase end\nfields\n~base 1\n~point 2\n~point 1\n",
    );
    stopped(
        "complete",
        "base start\nbase end\nfields\nmiddle\n~derived 2 3\n~base 1\n~point 3\n~point 2\n~point 1\n",
    );
}

#[test]
fn a_diagnostic_in_the_constructor_runs_no_destructor() {
    runs(
        &format!(
            "{POINT}
CLASS Line
    PUBLIC first AS Point
    PUBLIC second AS Point
    PUBLIC FUNCTION CONSTRUCTOR(zero AS INTEGER)
        SELF.first = NEW Point(1)
        PRINT \"before\"
        PRINT 1 % zero
        SELF.second = NEW Point(2)
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET line AS Line = NEW Line(0)
END FUNCTION
"
        ),
        "before\n",
        1,
    );
}

/// `bnc` has no value that is a class or one of its subclasses, so only `bni`
/// can ask.
#[test]
fn is_does_not_give_the_object_as_the_subclass_before_that() {
    let folder = TestDir::new("field-initialization-is").expect("a folder");
    let program = folder.join("main.bn");
    let source = "CLASS Part
    PUBLIC FUNCTION CONSTRUCTOR(at AS STRING)
        Ask(at)
    END FUNCTION
END CLASS

CLASS Base
    PUBLIC STATIC known AS WEAK Base OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
        Base.known = SELF
        Ask(\"base\")
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        Test(\"~base\", SELF)
    END FUNCTION
END CLASS

CLASS Derived EXTENDS Base
    PUBLIC part AS Part = NEW Part(\"fields\")
    PUBLIC last AS Part
    PUBLIC FUNCTION CONSTRUCTOR()
        SELF.last = NEW Part(\"last\")
        Ask(\"end\")
    END FUNCTION
END CLASS

FUNCTION Test(at AS STRING, value AS Base OR Derived) AS VOID
    PRINT at, value IS Derived, value IS Base
END FUNCTION

FUNCTION Ask(at AS STRING) AS VOID
    IF Base.known IS Base AS known THEN Test(at, known)
END FUNCTION

FUNCTION Start() AS VOID
    LET made AS Derived = NEW Derived()
    Ask(\"made\")
END FUNCTION
";
    std::fs::write(&program, source).expect("write the program");
    let output = bni().arg("run").arg(&program).output().expect("run bni");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        "base FALSE TRUE\nfields FALSE TRUE\nlast FALSE TRUE\nend TRUE TRUE\nmade TRUE TRUE\n~base FALSE TRUE\n",
        "{output:?}"
    );
}

/// Every statement and every expression form that can hold a use.
#[test]
fn a_use_inside_any_statement_or_expression_is_refused() {
    let code = "FIELD_NOT_INITIALIZED";
    for used in [
        "LET [a, b] = SELF.first.pair",
        "INPUT SELF.first.name, SELF.first.name",
        "INPUT \"name\", SELF.first.name",
        "STOP SELF.first.x",
        "FOR EACH n IN SELF.first.pair",
        "FOR i = 1 TO SELF.first.x",
        "FOR i = SELF.first.x TO 9",
        "FOR i = 1 TO 9 STEP SELF.first.x",
        "WHILE SELF.first.x > 0",
        "IF SELF.first.x > 0 THEN PRINT 1",
        "LET n AS FLOAT = SELF.first.x AS FLOAT",
        "LET n AS INTEGER = LEN(SELF.first.pair)",
        "LET n AS INTEGER = -SELF.first.x",
        "LET n AS INTEGER = SELF.first.x++",
        "LET n AS INTEGER = 1 + SELF.first.x",
        "LET n AS INTEGER = SELF.first.pair[0]",
        "LET n AS INTEGER[2] = [1, SELF.first.x]",
        "LET n AS Point = NEW Point(SELF.first.x)",
        "LET n AS STRING = STR(SELF.first.x)",
    ] {
        let end = if used.starts_with("FOR") {
            "\n        END FOR"
        } else if used.starts_with("WHILE") {
            "\n        END WHILE"
        } else {
            ""
        };
        refused(&format!("        {used}{end}\n{BOTH}"), code, used);
    }
    refused(
        "        REPEAT\n            PRINT 1\n        UNTIL SELF.first.x = 0\n        END REPEAT",
        code,
        "UNTIL",
    );
    refused(
        "        SELF.first = NEW Point(1)\n        WHILE flag\n            CONTINUE WHILE\n        END WHILE\n        PRINT SELF.second.x\n        SELF.second = NEW Point(2)",
        code,
        "PRINT SELF.second.x",
    );
}

/// `CONTINUE` goes to the test of a `REPEAT`, `EXIT` to the code after it, and
/// code after a jump has a path of its own.
#[test]
fn a_jump_takes_what_it_assigned_with_it() {
    runs(
        "CLASS Box
    PUBLIC text AS STRING OR NULL
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        LET turns AS INTEGER = 0
        REPEAT
            turns += 1
            SELF.text = \"turn\" + STR(turns)
            IF turns < n THEN CONTINUE REPEAT
            PRINT \"last\"
        UNTIL SELF.text IS NULL OR turns >= n
        END REPEAT
        LET [first, second] = [turns, 7]
        PRINT first + second
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET box AS Box = NEW Box(3)
    IF box.text IS STRING AS text THEN PRINT text
END FUNCTION
",
        "last\n10\nturn3\n",
        0,
    );
    refused(
        "        SELF.first = NEW Point(1)\n        REPEAT\n            IF flag THEN CONTINUE REPEAT\n            SELF.second = NEW Point(2)\n        UNTIL TRUE\n        END REPEAT",
        "FIELD_NOT_INITIALIZED",
        "CONSTRUCTOR(flag",
    );
}
