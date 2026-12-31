// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A vector as a row of a vector literal (0.7.md, "Vector literals take a
//! declared destination"): its elements are copied before the assignment.

use super::computed_dimensions::{prints, start, stops};
use super::vector_alternatives::refuses;

#[test]
fn a_vector_is_a_row_of_a_literal() {
    prints(
        "row-fixed",
        "",
        "LET r AS INTEGER[2] = [1, 2]
LET b AS INTEGER[2][2] = [r, r]
b[0][0] = 9
PRINT b, r
b = [[5, 6], r]
r[0] = 7
PRINT b, LEN([r, r]), [r, [3, 4]]
LET s AS STRING[2] = [\"a\" + \"b\", \"c\"]
LET t AS STRING[2][2] = [s, [\"d\", \"e\"]]
s[0] = \"z\"
PRINT t, s
LET cube AS INTEGER[2][2][2] = [b, [r, [0, 1]]]
PRINT cube, [cube[1], b]",
        "[[9, 2], [1, 2]] [1, 2]\n[[5, 6], [1, 2]] 4 [[7, 2], [3, 4]]\n\
         [[ab, c], [d, e]] [z, c]\n[[[5, 6], [1, 2]], [[7, 2], [0, 1]]] \
         [[[7, 2], [0, 1]], [[5, 6], [1, 2]]]\n",
    );
}

#[test]
fn an_assignment_exchanges_the_rows_of_its_target() {
    prints(
        "row-exchange",
        "",
        "LET b AS INTEGER[2][2] = [[1, 2], [3, 4]]
LET v AS INTEGER[n][m] = [[1, 2], [3, 4], [5, 6]]
LET s AS STRING[2][m] = [[\"a\" + \"b\", \"c\"], [\"d\", \"e\"]]
FOR i = 1 TO 3
    b = [b[1], b[0]]
    v = [v[2], v[0], v[1]]
    s = [s[1], s[0]]
END FOR
PRINT b, v, s
v = [v[2], v[0], v[1]]
PRINT v",
        "[[3, 4], [1, 2]] [[1, 2], [3, 4], [5, 6]] [[d, e], [ab, c]]\n\
         [[5, 6], [1, 2], [3, 4]]\n",
    );
}

#[test]
fn a_row_of_computed_dimensions_is_compared_when_the_program_runs() {
    prints(
        "row-computed",
        "",
        "LET r AS INTEGER[m] = [1, 2]
LET fixed AS INTEGER[2] = [3, 4]
LET b AS INTEGER[2][m] = [r, fixed]
LET c AS INTEGER[n][m] = [fixed, r, [8, 9]]
r[0] = 0
PRINT b, c, LEN([r, r]), [r, fixed]
LET total AS INTEGER = 0
FOR EACH x IN [r, fixed]
    total = total + x
END FOR
PRINT total",
        "[[1, 2], [3, 4]] [[3, 4], [1, 2], [8, 9]] 4 [[0, 2], [3, 4]]\n9\n",
    );
    for (label, body) in [
        (
            "second",
            "LET a AS INTEGER[m]\nLET b AS INTEGER[n]\nPRINT LEN([a, b])",
        ),
        (
            "literal",
            "LET a AS INTEGER[m]\nLET v AS INTEGER[2][m] = [a, [1, 2, 3]]\nPRINT v",
        ),
        (
            "all",
            "LET a AS INTEGER[n]\nLET v AS INTEGER[2][m] = [a, a]\nPRINT v",
        ),
        (
            "assigned",
            "LET a AS INTEGER[m]\nLET b AS INTEGER[n]\nLET v AS INTEGER[2][m]\nv = [a, b]\nPRINT v",
        ),
    ] {
        let label = format!("row-other-{label}");
        stops(&label, body, "", "VECTOR_LENGTH_MISMATCH");
    }
}

#[test]
fn rows_hold_objects_and_reach_every_destination() {
    prints(
        "row-destinations",
        "CLASS Box
    PUBLIC n AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS

CLASS Kid EXTENDS Box
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SUPER(n)
    END FUNCTION
END CLASS

STRUCT Pair
    a AS INTEGER
    s AS STRING
END STRUCT

STRUCT Board
    cells AS INTEGER[2][2]
END STRUCT

FUNCTION Twice(r AS INTEGER[2]) AS INTEGER[2][2]
    RETURN [r, r]
END FUNCTION

FUNCTION Corner(g AS INTEGER[][2]) AS INTEGER
    RETURN g[1][1]
END FUNCTION

",
        "LET r AS INTEGER[2] = [1, 2]
PRINT Twice(r), Corner([r, r, [3, 4]]), [Twice(r)[0], r]
LET board AS Board
board.cells = [r, [5, 6]]
PRINT board.cells
LET kids AS Kid[2] = [NEW Kid(1), NEW Kid(2)]
LET boxes AS Box[2][2] = [kids, [NEW Box(3), kids[0]]]
boxes = [boxes[1], boxes[0]]
PRINT boxes[0][0].n, boxes[1][1].n
LET same AS Box[m] = kids
PRINT same[1].n
LET pairs AS Pair[2] = [[1, \"p\" + \"q\"], [2, \"r\"]]
LET many AS Pair[2][2] = [pairs, [[3, \"s\"], pairs[0]]]
pairs[0].s = \"new\"
PRINT many[0][0].s, many[1][1].s, many[1][0].a",
        "[[1, 2], [1, 2]] 2 [[1, 2], [1, 2]]\n[[1, 2], [5, 6]]\n3 2\n2\npq pq 3\n\
         end 3\nend 1\nend 2\n",
    );
}

#[test]
fn a_vector_that_is_no_row_is_refused() {
    for (label, body) in [
        (
            "long",
            "LET r AS INTEGER[3]\nLET b AS INTEGER[2][2] = [r, r]\nPRINT b",
        ),
        (
            "type",
            "LET r AS STRING[2]\nLET b AS INTEGER[2][2] = [r, r]\nPRINT b",
        ),
        (
            "rank",
            "LET r AS INTEGER[2]\nLET b AS INTEGER[2] = [r, r]\nPRINT b",
        ),
        ("ragged", "LET r AS INTEGER[2]\nPRINT LEN([r, [1, 2, 3]])"),
        ("mixed", "LET r AS INTEGER[2]\nPRINT LEN([r, 1])"),
        ("wide", "LET r AS INT64[2]\nPRINT LEN([[1, 2], r])"),
        (
            "computed",
            "LET r AS INTEGER[m]\nLET b AS INTEGER[2][2] = [r, r]\nPRINT b",
        ),
        (
            "region",
            "LET p AS POINTER TO INTEGER[] = NEW INTEGER[2]\nLET b AS INTEGER[2][m] = [p, p]\nPRINT b",
        ),
        (
            "region-vector",
            "LET p AS POINTER TO INTEGER[] = NEW INTEGER[2]\nLET b AS INTEGER[m] = p\nPRINT b",
        ),
        (
            "region-assigned",
            "LET p AS POINTER TO INTEGER[] = NEW INTEGER[2]\nLET b AS INTEGER[m]\nb = p\nPRINT b",
        ),
    ] {
        refuses(
            &format!("row-refused-{label}"),
            &start(body),
            "TYPE_MISMATCH",
        );
    }
}
