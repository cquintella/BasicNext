// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The storage of an alternative with several vectors of one element type
//! (0.7.md, "Testing a vector"): each place keeps the vector of the member it
//! holds, releases what it held before, and no read leaves that vector.

use super::support;

#[cfg(unix)]
use support::matrix::{leak_failures, sanitizer_failures};
use support::{
    TestDir,
    matrix::{Cell, run_three_mode_matrix},
};

const DECLARATIONS: &str = "STRUCT Point
    x AS INTEGER
    label AS STRING
END STRUCT

CLASS Tag
    PUBLIC n AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS
";

/// A program that runs `Use(i)`, of this `body`, three times.
fn cell(name: &str, declarations: &str, body: &str, expected: &str) -> Cell {
    let body = body.replace('\n', "\n    ");
    Cell {
        name: name.to_owned(),
        source: format!(
            "{DECLARATIONS}
{declarations}
FUNCTION Use(i AS INTEGER) AS VOID
    LET n AS INTEGER = 3
    {body}
END FUNCTION

FUNCTION Start() AS VOID
    FOR i AS INTEGER = 1 TO 3
        Use(i)
    END FOR
END FUNCTION
"
        ),
        expected: expected.repeat(3),
    }
}

fn cells() -> Vec<Cell> {
    vec![
        cell(
            "local",
            "",
            "LET v AS STRING[1] OR STRING[2] OR STRING[n] OR NULL = [\"a\" + STR(n), \"b\" + STR(n)]
LET w AS STRING[1] OR STRING[2] OR STRING[n] OR NULL = v
v = [\"c\" + STR(n)]
LET long AS STRING[n] = [\"d\" + STR(n), \"e\", \"f\" + STR(n)]
w = long
long[0] = \"g\" + STR(n)
v = w
IF v IS STRING[] THEN
    LET c AS STRING[n] = v
    c[2] = \"h\" + STR(n)
    PRINT c, v, w
END IF
w = NULL
PRINT w IS NULL, v IS STRING[2]",
            "[d3, e, h3] [d3, e, f3] [d3, e, f3]\nTRUE FALSE\n",
        ),
        cell(
            "objects",
            "",
            "LET v AS Tag[1] OR Tag[2] = [NEW Tag(1), NEW Tag(2)]
v = [NEW Tag(3)]
PRINT v IS Tag[1]
IF v IS Tag[1] THEN
    v[0] = NEW Tag(4)
END IF
PRINT \"last\"",
            "end 1\nend 2\nTRUE\nend 3\nlast\nend 4\n",
        ),
        cell(
            "structs",
            "",
            "LET one AS Point[1] = [[1, \"p\" + STR(n)]]
LET two AS Point[2] = [[2, \"q\" + STR(n)], [3, \"r\" + STR(n)]]
LET v AS Point[1] OR Point[2] OR Point[n] = one
v = two
LET w AS Point[1] OR Point[2] OR Point[n] = v
v = one
IF w IS Point[2] THEN
    w[1].label = \"s\" + STR(n)
    PRINT w[0].label, w[1].label, two[1].label
END IF
PRINT v IS Point[1]",
            "q3 s3 r3\nTRUE\n",
        ),
        cell(
            "fields",
            "CLASS Holder
    PUBLIC v AS STRING[1] OR STRING[2][2] OR NULL = NULL
    PUBLIC STATIC s AS STRING[1] OR STRING[2][2] OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Give() AS STRING[1] OR STRING[2][2] OR NULL
        RETURN SELF.v
    END FUNCTION
END CLASS
",
            "LET h AS Holder = NEW Holder()
h.v = [[\"a\" + STR(n), \"b\"], [\"c\", \"d\" + STR(n)]]
LET kept AS STRING[1] OR STRING[2][2] OR NULL = h.Give()
Holder.s = h.v
h.v = [\"e\" + STR(n)]
PRINT kept, h.v, Holder.s
PRINT h.v IS STRING[1], Holder.s IS STRING[][2]
Holder.s = NULL",
            "[[a3, b], [c, d3]] [e3] [[a3, b], [c, d3]]\nTRUE TRUE\n",
        ),
        cell(
            "computed-member",
            "FUNCTION Widen(v AS STRING[2] OR STRING[3]) AS STRING[2] OR STRING[3] OR NULL
    LET m AS INTEGER = 3
    LET c AS STRING[2] OR STRING[m] = v
    LET d AS STRING[m] = [\"x\", \"y\", \"z\"]
    IF v IS STRING[3] THEN
        d = v
    END IF
    PRINT c = v, c, d
    RETURN v
END FUNCTION
",
            "PRINT Widen([\"a\" + STR(n), \"b\", \"c\" + STR(n)]) IS STRING[3]
LET r AS STRING[2] OR STRING[3] OR NULL = Widen([\"a\" + STR(n), \"b\"])
PRINT r",
            "TRUE [a3, b, c3] [a3, b, c3]\nTRUE\nTRUE [a3, b] [x, y, z]\n[a3, b]\n",
        ),
    ]
}

#[test]
fn each_member_has_its_own_storage() {
    let directory = TestDir::new("same-element-storage").expect("create test directory");
    run_three_mode_matrix(&cells(), &directory, &[], &[], &[]);
}

#[cfg(unix)]
#[test]
fn a_place_releases_the_member_it_held() {
    let leaks = leak_failures(&cells(), "same-element-leaks");
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}

#[cfg(unix)]
#[test]
fn no_read_leaves_the_member_held() {
    let faults = sanitizer_failures(&cells(), "same-element-asan");
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
