// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A region of `STRING` (0.7.md, "Pointer regions under ARC"): `NEW STRING[n]`
//! starts with empty texts, holds each text written to it, and ends them all
//! when its last strong reference ends.

use super::support;

#[cfg(unix)]
use support::matrix::{leak_failures, sanitizer_failures};
use support::{
    TestDir, assert_all_stop,
    matrix::{Cell, run_three_mode_matrix},
};

/// A program whose `Start` runs `body`, after `declarations`.
fn cell(name: &str, declarations: &str, body: &str, expected: &str) -> Cell {
    Cell {
        name: name.to_owned(),
        source: format!("{declarations}\nFUNCTION Start() AS VOID\n{body}END FUNCTION\n"),
        expected: expected.to_owned(),
    }
}

fn check(label: &str, cells: &[Cell]) {
    let directory = TestDir::new(label).expect("create test directory");
    run_three_mode_matrix(cells, &directory, &[], &[], &[]);
}

/// A text made at run time, so its buffer is counted and not a literal.
const MAKE: &str = "FUNCTION Text(n AS INTEGER) AS STRING
    RETURN \"t\" + (n AS STRING)
END FUNCTION
";

fn in_one_function() -> Vec<Cell> {
    vec![
        cell(
            "defaults",
            "",
            "    LET n AS INTEGER = 3
    LET x AS POINTER TO STRING[] = NEW STRING[n]
    PRINT LEN(x), LEN(x[0]), x[2] = \"\"
",
            "3 0 TRUE\n",
        ),
        cell(
            "write, replace and read",
            MAKE,
            "    LET x AS POINTER TO STRING[] = NEW STRING[2]
    x[0] = Text(1)
    x[0] = Text(2)
    x[1] = x[0] + \"!\"
    x[0] = x[0]
    PRINT x[0], x[1]
",
            "t2 t2!\n",
        ),
        cell(
            "every element in a loop",
            MAKE,
            "    LET n AS INTEGER = 1000
    LET x AS POINTER TO STRING[] = NEW STRING[n]
    FOR i AS INTEGER = 0 TO n - 1
        x[i] = Text(i)
    END FOR
    PRINT x[0], x[999]
",
            "t0 t999\n",
        ),
        cell(
            "no elements",
            "",
            "    LET x AS POINTER TO STRING[] = NEW STRING[0]\n    PRINT LEN(x)\n",
            "0\n",
        ),
        cell(
            "one element",
            MAKE,
            "    LET x AS POINTER TO STRING = NEW STRING
    x[0] = Text(1)
    PRINT x[0]
",
            "t1\n",
        ),
        cell(
            "an open vector parameter",
            &format!(
                "{MAKE}
FUNCTION Count(v AS STRING[]) AS INTEGER
    PRINT v[1]
    RETURN LEN(v)
END FUNCTION
"
            ),
            "    LET x AS POINTER TO STRING[] = NEW STRING[2]
    x[1] = Text(1)
    PRINT Count(x)
",
            "t1\n2\n",
        ),
        cell(
            "a declared length",
            MAKE,
            "    LET x AS POINTER TO STRING[2] = NEW STRING[2]
    x[1] = Text(7)
    PRINT LEN(x), x[1]
",
            "2 t7\n",
        ),
    ]
}

/// Regions that share, outlive or replace one another.
fn aliases() -> Vec<Cell> {
    vec![

        cell(
            "an alias after RELEASE",
            MAKE,
            "    LET a AS POINTER TO STRING[] = NEW STRING[2]
    a[0] = Text(5)
    LET b AS POINTER TO STRING[] = a
    RELEASE a
    b[1] = b[0] + \"x\"
    PRINT b[0], b[1], LEN(b)
",
            "t5 t5x 2\n",
        ),
        cell(
            "a text outlives its region",
            MAKE,
            "    LET a AS POINTER TO STRING[] = NEW STRING[1]
    a[0] = Text(6)
    LET kept AS STRING = a[0]
    RELEASE a
    PRINT kept
",
            "t6\n",
        ),
        cell(
            "a region replaced by another",
            MAKE,
            "    LET a AS POINTER TO STRING[] = NEW STRING[1]
    a[0] = Text(1)
    a = NEW STRING[2]
    a[1] = Text(2)
    PRINT LEN(a), a[0], a[1]
",
            "2  t2\n",
        ),
        cell(
            "through POINTER TO VOID",
            MAKE,
            "    LET a AS POINTER TO STRING[] = NEW STRING[2]
    a[1] = Text(3)
    LET raw AS POINTER TO VOID = a
    RELEASE a
    PRINT raw IS POINTER TO STRING[], raw IS POINTER TO STRING[2], raw IS POINTER TO STRING[3], raw IS POINTER TO INTEGER[]
    LET back AS POINTER TO STRING[] = raw
    PRINT back[1]
",
            "TRUE TRUE FALSE FALSE\nt3\n",
        ),
    ]
}

fn across_owners() -> Vec<Cell> {
    vec![
        cell(
            "a parameter and a result",
            &format!(
                "{MAKE}
FUNCTION Fill(x AS POINTER TO STRING[]) AS VOID
    x[0] = Text(8)
END FUNCTION

FUNCTION Made() AS POINTER TO STRING[]
    LET x AS POINTER TO STRING[] = NEW STRING[1]
    Fill(x)
    RETURN x
END FUNCTION

FUNCTION First() AS STRING
    LET x AS POINTER TO STRING[] = Made()
    RETURN x[0]
END FUNCTION
"
            ),
            "    LET x AS POINTER TO STRING[] = Made()\n    PRINT x[0], Made()[0], First()\n",
            "t8 t8 t8\n",
        ),
        cell(
            "a class field",
            &format!(
                "{MAKE}
CLASS Names
    PUBLIC items AS POINTER TO STRING[] OR NULL = NULL
    PUBLIC sure AS POINTER TO STRING[] = NEW STRING[1]
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.items = NEW STRING[n]
        SELF.sure[0] = Text(n)
    END FUNCTION
END CLASS
"
            ),
            "    LET names AS Names = NEW Names(2)
    names.sure[0] = names.sure[0] + \"s\"
    LET held AS POINTER TO STRING[] OR NULL = names.items
    IF held IS POINTER TO STRING[] THEN
        held[1] = Text(4)
        PRINT LEN(held), held[1]
    END IF
    PRINT names.sure[0]
",
            "2 t4\nt2s\n",
        ),
        cell(
            "a STRUCT field",
            &format!(
                "{MAKE}\nSTRUCT Page\n    lines AS POINTER TO STRING[] = NEW STRING[1]\nEND STRUCT\n"
            ),
            "    LET a AS Page
    a.lines[0] = Text(1)
    LET b AS Page = a
    b.lines[0] = Text(2)
    PRINT a.lines[0]
",
            "t2\n",
        ),
    ]
}

/// A region made and ended on the thread of a task. The pool keeps its threads,
/// and their storage, to the end of the program, so leaks are not looked for.
#[test]
fn a_task_makes_and_ends_a_region_of_string() {
    let cells = [cell(
        "a task",
        &format!(
            "{MAKE}
FUNCTION Work(n AS INTEGER) AS STRING
    LET x AS POINTER TO STRING[] = NEW STRING[n]
    x[n - 1] = Text(n)
    RETURN x[n - 1]
END FUNCTION
"
        ),
        "    LET t AS Task OR Error = ASYNC(Work, 3)
    IF t IS Error THEN
        PRINT t
    ELSE
        LET r AS STRING OR Error = AWAIT(t, 10000)
        IF r IS STRING THEN
            PRINT r
        END IF
    END IF
",
        "t3\n",
    )];
    check("string-region-task", &cells);
    #[cfg(unix)]
    {
        let failures = sanitizer_failures(&cells, "string-region-task-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[test]
fn a_region_of_string_holds_and_ends_its_texts() {
    let mut cells = in_one_function();
    cells.extend(aliases());
    check("string-region", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "string-region-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[test]
fn a_region_of_string_crosses_functions_and_fields() {
    let cells = across_owners();
    check("string-region-owners", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "string-region-owners-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// A `STATIC` keeps its region to the end of the program.
#[test]
fn a_static_holds_a_region_of_string() {
    let cells = [cell(
        "a STATIC",
        &format!(
            "{MAKE}
CLASS Shared
    PUBLIC STATIC names AS POINTER TO STRING[] = NEW STRING[2]
END CLASS
"
        ),
        "    Shared.names[1] = Text(9)
    Shared.names[1] = Shared.names[1] + \"z\"
    PRINT Shared.names[1]
",
        "t9z\n",
    )];
    check("string-region-static", &cells);
    #[cfg(unix)]
    {
        let failures = sanitizer_failures(&cells, "string-region-static-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[test]
fn a_region_of_string_stops_as_a_numeric_one() {
    let start = |body: &str| format!("FUNCTION Start() AS VOID\n{body}END FUNCTION\n");
    for (label, body, before, code) in [
        (
            "string-region-bound",
            "    LET x AS POINTER TO STRING[] = NEW STRING[2]\n    PRINT \"in\"\n    LET i AS INTEGER = 2\n    x[i] = \"a\"\n",
            "in\n",
            "INDEX_OUT_OF_BOUNDS",
        ),
        (
            "string-region-read-bound",
            "    LET x AS POINTER TO STRING[] = NEW STRING[0]\n    PRINT \"in\"\n    LET i AS INTEGER = 0\n    PRINT x[i]\n",
            "in\n",
            "INDEX_OUT_OF_BOUNDS",
        ),
        (
            "string-region-null",
            "    LET x AS POINTER TO STRING[] OR NULL = NULL\n    PRINT \"in\"\n    PRINT x[0]\n",
            "in\n",
            "NULL_POINTER_ACCESS",
        ),
        (
            "string-region-negative",
            "    LET n AS INTEGER = -1\n    PRINT \"in\"\n    LET x AS POINTER TO STRING[] = NEW STRING[n]\n    PRINT LEN(x)\n",
            "in\n",
            "ALLOCATION_SIZE_INVALID",
        ),
        (
            "string-region-large",
            "    LET n AS INT64 = 2147483648\n    PRINT \"in\"\n    LET x AS POINTER TO STRING[] = NEW STRING[n]\n    PRINT LEN(x)\n",
            "in\n",
            "ALLOCATION_TOO_LARGE",
        ),
        (
            "string-region-other-element",
            "    LET x AS POINTER TO STRING[] = NEW STRING[1]\n    LET raw AS POINTER TO VOID = x\n    PRINT \"in\"\n    LET y AS POINTER TO INTEGER[] = raw\n    PRINT LEN(y)\n",
            "in\n",
            "POINTER_TYPE_MISMATCH",
        ),
    ] {
        assert_all_stop(label, &start(body), before, code);
    }
}

/// What `bni check` refuses, each with its code.
#[test]
fn a_wrong_region_of_string_is_refused() {
    for (body, code) in [
        (
            "    LET x AS POINTER TO INTEGER[] = NEW STRING[2]\n",
            "TYPE_MISMATCH",
        ),
        (
            "    LET x AS POINTER TO STRING[] = NEW INTEGER[2]\n",
            "TYPE_MISMATCH",
        ),
        (
            "    LET x AS POINTER TO STRING[] = NEW STRING[1]\n    x[0] = 1\n",
            "TYPE_MISMATCH",
        ),
        (
            "    LET x AS POINTER TO STRING[] = NEW STRING[\"a\"]\n",
            "ALLOCATION_SIZE_INVALID",
        ),
        (
            "    LET x AS POINTER TO STRING[] = NEW STRING[-1]\n",
            "ALLOCATION_SIZE_INVALID",
        ),
        (
            "    LET x AS POINTER TO STRING[] = NEW STRING(2)\n",
            "E0101",
        ),
        (
            "    LET x AS POINTER TO BOOLEAN[] = NEW BOOLEAN[2]\n",
            "E0101",
        ),
    ] {
        let source = format!("FUNCTION Start() AS VOID\n{body}END FUNCTION\n");
        let directory = TestDir::new("string-region-refused").expect("create test directory");
        let path = directory.join("main.bn");
        std::fs::write(&path, &source).expect("write program");
        let output = support::bni()
            .arg("check")
            .arg(&path)
            .output()
            .expect("run bni check");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "accepted:\n{source}");
        assert!(
            stderr.contains(&format!("error[{code}]")),
            "{code} expected for:\n{source}\n{stderr}"
        );
    }
}
