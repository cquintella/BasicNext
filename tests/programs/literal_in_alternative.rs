// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Bracket literals whose destination is an alternative (0.7.md, "Bracket
//! literals in alternative types").

use super::support::{self, TestDir, assert_all_print};
use super::vector_alternatives::refuses;
use std::fmt::Write as _;
use std::time::Duration;

const TYPES: &str = "STRUCT P
    x AS INTEGER
    y AS INTEGER
END STRUCT
STRUCT Name
    first AS STRING
    age AS INTEGER
END STRUCT
STRUCT Aged
    first AS STRING
    age AS INT64
END STRUCT
STRUCT Bag
    items AS INTEGER[2]
END STRUCT
STRUCT Nested
    inner AS INT16[2] OR NULL = NULL
    tail AS INTEGER
END STRUCT
";

fn program(declarations: &str, body: &str) -> String {
    let body = body.trim_end().replace('\n', "\n    ");
    format!("{TYPES}{declarations}FUNCTION Start() AS VOID\n    {body}\nEND FUNCTION\n")
}

#[test]
fn literal_in_alternative_takes_the_member_that_accepts_it_in_every_place() {
    assert_all_print(
        "literal-in-alternative-places",
        &program(
            "CLASS Holder
    PUBLIC v AS INT16[2] OR NULL = [5, 6]
    PUBLIC ps AS P[2] OR NULL = [[7, 8], [9, 10]]
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
FUNCTION Vector() AS INT16[2] OR Error
    RETURN [11, 22]
END FUNCTION
FUNCTION Record() AS P OR Error
    RETURN [33, 44]
END FUNCTION
FUNCTION Take(v AS INT16[2] OR NULL, p AS P OR NULL, b AS Bag[2] OR NULL) AS VOID
    IF v IS INT16[2] AND p IS P AND b IS Bag[2] THEN
        PRINT v, p.x, p.y, b[0].items, b[1].items
    END IF
END FUNCTION
",
            "LET v AS INT16[2] OR NULL = [11, 22]
LET p AS P OR NULL = [1, 2]
LET b AS Bag[2] OR NULL = [[[1, 2]], [[3, 4]]]
Take(v, p, b)
v = [12, 23]
p = [3, 4]
b = [[[5, 6]], [[7, 8]]]
Take(v, p, b)
Take([13, 24], [5, 6], [[[9, 10]], [[11, 12]]])
LET r AS INT16[2] OR Error = Vector()
IF r IS INT16[2] THEN
    PRINT r
END IF
LET s AS P OR Error = Record()
IF s IS P THEN
    PRINT s.x, s.y
END IF
LET h AS Holder = NEW Holder()
Take(h.v, [0, 0], [[[0, 0]], [[0, 0]]])
h.v = [14, 25]
Take(h.v, [0, 0], [[[0, 0]], [[0, 0]]])
LET ps AS P[2] OR NULL = h.ps
IF ps IS P[2] THEN
    PRINT ps[0].y, ps[1].y
END IF
LET n AS Nested OR NULL = [[1, 2], 3]
IF n IS Nested THEN
    PRINT n.inner IS INT16[2], n.tail
END IF",
        ),
        "[11, 22] 1 2 [1, 2] [3, 4]
[12, 23] 3 4 [5, 6] [7, 8]
[13, 24] 5 6 [9, 10] [11, 12]
[11, 22]
33 44
[5, 6] 0 0 [0, 0] [0, 0]
[14, 25] 0 0 [0, 0] [0, 0]
8 10
TRUE 3
",
    );
}

#[test]
fn literal_in_alternative_prefers_the_type_it_has_with_no_destination() {
    assert_all_print(
        "literal-in-alternative-order",
        &program(
            "",
            "LET a AS INT64[2] OR INTEGER[2] = [1, 2]
PRINT a IS INTEGER[2], a IS INT64[2]
LET b AS INTEGER[2] OR INT64[2] = [1, 3000000000]
PRINT b IS INTEGER[2], b IS INT64[2]
LET c AS P OR INTEGER[2] = [1, 2]
PRINT c IS P, c IS INTEGER[2]
LET d AS Name OR INTEGER[2] = [\"Ana\", 30]
IF d IS Name THEN
    PRINT d.first, d.age
END IF
LET e AS INTEGER[3] OR INT64[2] = [1, 2]
PRINT e IS INTEGER[3], e IS INT64[2]
LET f AS FLOAT32[2] OR FLOAT[2] = [1.5, 2.5]
PRINT f IS FLOAT32[2], f IS FLOAT[2]",
        ),
        "TRUE FALSE\nFALSE TRUE\nFALSE TRUE\nAna 30\nFALSE TRUE\nFALSE TRUE\n",
    );
}

#[test]
fn literal_in_alternative_is_refused_when_no_member_or_two_accept_it() {
    for (label, line, code) in [
        (
            "two-vectors",
            "LET v AS INT16[2] OR INT64[2] = [1, 2]",
            "TYPE_MISMATCH",
        ),
        (
            "two-structs",
            "LET v AS Name OR Aged = [\"Ana\", 3]",
            "TYPE_MISMATCH",
        ),
        (
            "no-vector",
            "LET v AS INT16[2] OR INT64[3] = [1, 2, 3, 4]",
            "TYPE_MISMATCH",
        ),
        (
            "not-fitting",
            "LET v AS INT16[2] OR NULL = [1, 70000]",
            "TYPE_MISMATCH",
        ),
        ("short-struct", "LET v AS P OR NULL = [1]", "TYPE_MISMATCH"),
        (
            "no-brackets",
            "LET v AS INTEGER OR NULL = [1, 2]",
            "TYPE_MISMATCH",
        ),
        (
            "unknown-name",
            "LET v AS P OR Name = [nope, 1]",
            "NAME_NOT_FOUND",
        ),
    ] {
        refuses(label, &program("", line), code);
    }
}

/// Each level has two members that take a literal, so that trying each of them
/// again below each other would analyse the innermost one 2^24 times.
#[test]
fn literal_in_alternative_nested_is_checked_in_bounded_time() {
    const LEVELS: usize = 24;
    let mut source = String::from(
        "STRUCT Left0\n    v AS INTEGER\n    w AS INTEGER\nEND STRUCT\nSTRUCT Right0\n    v AS INTEGER\n    w AS STRING\nEND STRUCT\n",
    );
    let mut literal = String::from("[1, \"a\"]");
    for level in 1..=LEVELS {
        let below = level - 1;
        for (name, last) in [("Left", "INTEGER"), ("Right", "STRING")] {
            writeln!(
                source,
                "STRUCT {name}{level}\n    v AS Left{below} OR Right{below} OR NULL = NULL\n    w AS {last}\nEND STRUCT"
            )
            .expect("write to a String");
        }
        literal = format!("[{literal}, \"a\"]");
    }
    writeln!(
        source,
        "FUNCTION Start() AS VOID\n    LET v AS Left{LEVELS} OR Right{LEVELS} = {literal}\n    PRINT v IS Right{LEVELS}\nEND FUNCTION"
    )
    .expect("write to a String");
    let directory = TestDir::new("literal-in-alternative-nested").expect("scratch directory");
    let path = directory.join("program.bn");
    std::fs::write(&path, source).expect("write the program");
    let output = support::run(
        support::bni().arg("run").arg(&path),
        None,
        Duration::from_secs(30),
    )
    .expect("run bni");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), "TRUE");
}
