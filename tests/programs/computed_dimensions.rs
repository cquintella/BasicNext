// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Local vectors whose dimensions are expressions (0.7.md, "Vectors"): each
//! dimension is evaluated once, when the declaration runs; an assignment
//! copies the elements, and the dimensions of both sides must be equal.

use std::time::Duration;

use super::support::{self, assert_all_print, assert_all_stop};

/// `Start` with `n = 3` and `m = 2`, which every body reads.
pub(crate) fn start(body: &str) -> String {
    let mut lines = String::new();
    for line in body.lines() {
        lines.push_str("    ");
        lines.push_str(line.trim_end());
        lines.push('\n');
    }
    format!(
        "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 3\n    LET m AS INTEGER = 2\n    \
         PRINT \"sizes\", n, m\n{lines}END FUNCTION\n"
    )
}

pub(crate) fn prints(label: &str, declarations: &str, body: &str, expected: &str) {
    let program = format!("{declarations}{}", start(body));
    assert_all_print(label, &program, &format!("sizes 3 2\n{expected}"));
}

pub(crate) fn stops(label: &str, body: &str, expected: &str, code: &str) {
    assert_all_stop(label, &start(body), &format!("sizes 3 2\n{expected}"), code);
}

#[test]
fn a_declaration_and_an_assignment_copy_the_elements() {
    prints(
        "computed-copy",
        "",
        "LET v AS INTEGER[n] = [1, 2, 3]
LET w AS INTEGER[n] = v
LET fixed AS INTEGER[3] = [7, 8, 9]
LET u AS INTEGER[n] = fixed
w[0] = 9
fixed[0] = 0
PRINT v, w, u, LEN(w)
w = v
v[1] = 5
PRINT v, w
w = [4, 5, 6]
w = w
PRINT w
w = fixed
PRINT w",
        "[1, 2, 3] [9, 2, 3] [7, 8, 9] 3\n[1, 5, 3] [1, 2, 3]\n[4, 5, 6]\n[0, 8, 9]\n",
    );
}

#[test]
fn every_dimension_may_be_computed() {
    prints(
        "computed-ranks",
        "",
        "LET a AS INTEGER[n][2]
a[2][1] = 7
LET b AS INTEGER[2][n]
b[1][2] = 8
LET c AS STRING[n][m]
c[2][1] = \"z\" + \"y\"
LET d AS FLOAT[2][n][m]
d[1][2][1] = 1.5
PRINT a, LEN(a), LEN(a[0])
PRINT b, LEN(b)
PRINT c, LEN(c)
PRINT d[1], LEN(d), LEN(d[1])
LET total AS INTEGER = 0
FOR EACH x IN b
    total = total + x
END FOR
PRINT total",
        "[[0, 0], [0, 0], [0, 7]] 6 2\n[[0, 0, 0], [0, 0, 8]] 6\n[[, ], [, ], [, zy]] 6\n\
         [[0.0, 0.0], [0.0, 0.0], [0.0, 1.5]] 12 6\n8\n",
    );
}

#[test]
fn a_literal_initializes_every_computed_dimension() {
    prints(
        "computed-literal",
        "",
        "LET v AS INTEGER[n][m] = [[1, 2], [3, 4], [5, 6]]
LET w AS INTEGER[n][m] = v
LET x AS STRING[2][m] = [[\"a\", \"b\"], [\"c\", \"d\"]]
v[0][0] = 9
PRINT v, w, x
w = v
PRINT w[0], LEN(w)",
        "[[9, 2], [3, 4], [5, 6]] [[1, 2], [3, 4], [5, 6]] [[a, b], [c, d]]\n[9, 2] 6\n",
    );
}

#[test]
fn a_row_is_a_vector_of_the_remaining_dimensions() {
    prints(
        "computed-row",
        "",
        "LET v AS STRING[n][m]
LET r AS STRING[m] = [\"a\" + \"b\", \"c\"]
v[1] = r
v[2] = [\"d\", \"e\"]
r[0] = \"x\"
r = v[2]
v[2][0] = \"new\"
PRINT v, r
v[0] = v[1]
v[1] = v[1]
v[1][1] = \"q\"
PRINT v
LET cube AS INTEGER[2][n][m]
LET side AS INTEGER[n][m] = [[1, 2], [3, 4], [5, 6]]
cube[1] = side
side[0][0] = 0
PRINT cube[1], LEN(cube[0])",
        "[[, ], [ab, c], [new, e]] [d, e]\n[[ab, c], [ab, q], [new, e]]\n\
         [[1, 2], [3, 4], [5, 6]] 6\n",
    );
}

#[test]
fn a_dimension_is_evaluated_once_when_the_declaration_runs() {
    prints(
        "computed-once",
        "FUNCTION Size(k AS INTEGER) AS INTEGER\n    PRINT \"size\", k\n    RETURN k\nEND FUNCTION\n\n",
        "LET v AS INTEGER[Size(2)] = [1, 2]
LET a, b AS INTEGER[Size(1)][Size(2)]
PRINT v, a, b",
        "size 2\nsize 1\nsize 2\n[1, 2] [[0, 0]] [[0, 0]]\n",
    );
}

#[test]
fn a_loop_declares_a_vector_of_another_size_each_turn() {
    prints(
        "computed-loop",
        "",
        "LET kept AS STRING[m]
FOR i = 1 TO 3
    LET v AS INTEGER[i][m]
    v[i - 1][1] = i
    LET s AS STRING[m] = [\"t\" + STR(i), \"u\"]
    LET t AS STRING[m] = s
    kept = t
    t = kept
    kept = kept
    PRINT v, LEN(v), kept
END FOR
PRINT kept",
        "[[0, 1]] 2 [t1, u]\n[[0, 0], [0, 2]] 4 [t2, u]\n[[0, 0], [0, 0], [0, 3]] 6 [t3, u]\n[t3, u]\n",
    );
}

#[test]
fn vectors_rotate_through_a_loop() {
    prints(
        "computed-rotate",
        "",
        "LET a AS STRING[m] = [\"a\" + \"1\", \"a\"]
LET b AS STRING[m] = [\"b\" + \"1\", \"b\"]
LET t AS STRING[m]
FOR i = 1 TO 5
    t = a
    a = b
    b = t
    IF i = 2 THEN
        a = [\"c\" + STR(i), \"c\"]
    END IF
END FOR
PRINT a, b, t",
        "[b1, b] [c2, c] [c2, c]\n",
    );
}

const BOX: &str = "CLASS Box
    PUBLIC n AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS

STRUCT Pair
    a AS INTEGER = 1
    list AS INTEGER[2]
    held AS Box OR NULL = NULL
END STRUCT

";

/// The objects end when the last vector that holds them lets them go.
#[test]
fn an_assignment_releases_what_it_replaces() {
    prints(
        "computed-objects",
        BOX,
        "LET v AS Box[m] = [NEW Box(1), NEW Box(2)]
LET w AS Box[m] = v
v = [NEW Box(3), NEW Box(4)]
PRINT \"both\", w[0].n, v[1].n
w = v
PRINT \"one\", w[0].n
LET g AS Box[1][m] = [[NEW Box(5), NEW Box(6)]]
g[0] = [g[0][1], g[0][1]]
PRINT \"row\", g[0][0].n
g[0] = v
PRINT \"last\"
v = w",
        "both 1 4\nend 1\nend 2\none 3\nend 5\nrow 6\nend 6\nlast\nend 3\nend 4\n",
    );
}

#[test]
fn structs_are_copied_with_their_own_vectors_and_references() {
    prints(
        "computed-structs",
        BOX,
        "LET v AS Pair[n][m]
v[2][1].list[1] = 5
v[2][1].held = NEW Box(1)
LET w AS Pair[n][m] = v
v[2][1].list[1] = 6
v[2][1].held = NULL
PRINT w[2][1].list, w[2][1].held IS Box, v[2][1].list
w = v
PRINT w[2][1].list, w[0][0].a, LEN(w)
LET row AS Pair[m]
row[0].a = 8
row[0].list[0] = 4
w[1] = row
row = v[0]
PRINT w[1][0].a, w[1][0].list, row[0].a
LET line AS Pair[m] = row
line = w[1]
line = line
PRINT line[0].a, line[1].a",
        "[0, 5] TRUE [0, 6]\nend 1\n[0, 6] 1 6\n8 [4, 0] 1\n8 1\n",
    );
}

#[test]
fn an_empty_dimension_leaves_no_element() {
    prints(
        "computed-empty",
        "",
        "LET z AS INTEGER = 0
LET a AS STRING[z][m]
LET b AS STRING[n][z]
LET c AS INTEGER[n][z][m]
LET d AS INTEGER[z] = []
LET e AS STRING[n][z] = b
b = e
b[1] = e[2]
FOR EACH x IN c
    PRINT x
END FOR
PRINT LEN(a), LEN(b), LEN(b[2]), LEN(c), LEN(c[0]), LEN(d), a, b",
        "0 0 0 0 0 0 [] [[], [], []]\n",
    );
}

#[test]
fn a_literal_dimension_takes_only_the_same_literal_one() {
    for (label, body, place) in [
        ("empty", "LET v AS INTEGER[3] = []\nPRINT v", "main.bn:5:27"),
        (
            "computed",
            "LET v AS INTEGER[n]\nLET w AS INTEGER[3] = v\nPRINT w",
            "main.bn:6:27",
        ),
    ] {
        let directory =
            support::TestDir::new(&format!("computed-fixed-{label}")).expect("create directory");
        let source = directory.join("main.bn");
        std::fs::write(&source, start(body)).expect("write program");
        let mut check = support::bni();
        check.arg("check").arg(&source);
        let mut output = support::run(&mut check, None, Duration::from_secs(60)).expect("run");
        output.accept_expected_status();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("error[TYPE_MISMATCH]"), "{stderr}");
        assert!(stderr.contains(place), "{stderr}");
    }
}

#[test]
fn an_open_parameter_takes_a_computed_first_dimension() {
    prints(
        "computed-open",
        "FUNCTION Last(v AS INTEGER[][2]) AS INTEGER\n    RETURN v[LEN(v) DIV 2 - 1][1]\nEND FUNCTION\n\n",
        "LET v AS INTEGER[n][2] = [[1, 2], [3, 4], [5, 6]]
LET w AS INTEGER[n][2] = v
PRINT Last(v), Last(w)",
        "6 6\n",
    );
}

#[test]
fn other_dimensions_stop_the_program() {
    for (label, body) in [
        ("let", "LET v AS INTEGER[n] = [1, 2]\nPRINT v"),
        (
            "let-long",
            "LET v AS STRING[m] = [\"a\", \"b\", \"c\"]\nPRINT v",
        ),
        (
            "assign",
            "LET v AS INTEGER[n]\nLET w AS INTEGER[m]\nw = v\nPRINT w",
        ),
        (
            "fixed",
            "LET v AS INTEGER[n]\nLET w AS INTEGER[2]\nv = w\nPRINT v",
        ),
        ("literal", "LET v AS STRING[n]\nv = [\"a\"]\nPRINT v"),
        (
            "inner",
            "LET v AS INTEGER[n][m]\nLET w AS INTEGER[n][n]\nw = v\nPRINT w",
        ),
        (
            "inner-let",
            "LET v AS INTEGER[m][m] = [[1, 2, 3], [4, 5, 6]]\nPRINT v",
        ),
        (
            "inner-empty",
            "LET v AS INTEGER[n][m]\nLET w AS INTEGER[n][m - 2]\nv = w\nPRINT v",
        ),
        ("row", "LET v AS INTEGER[n][m]\nv[1] = [8, 9, 1]\nPRINT v"),
        (
            "row-computed",
            "LET v AS STRING[n][m]\nLET r AS STRING[n]\nv[1] = r\nPRINT v",
        ),
        (
            "from-row",
            "LET v AS INTEGER[n][m]\nLET r AS INTEGER[n]\nr = v[1]\nPRINT r",
        ),
        (
            "cube",
            "LET v AS INTEGER[2][n][m]\nLET r AS INTEGER[n][n]\nv[1] = r\nPRINT v",
        ),
    ] {
        stops(
            &format!("computed-other-{label}"),
            body,
            "",
            "VECTOR_LENGTH_MISMATCH",
        );
    }
}

#[test]
fn an_impossible_dimension_stops_the_program() {
    for (label, body, code) in [
        (
            "negative",
            "LET v AS INTEGER[n][m - 5]\nPRINT v",
            "INVALID_VECTOR_DIMENSION",
        ),
        (
            "negative-let",
            "LET v AS INTEGER[m - 5] = [1]\nPRINT v",
            "INVALID_VECTOR_DIMENSION",
        ),
        (
            "product",
            "LET k AS INTEGER = 65536\nLET v AS INTEGER[k][k]\nPRINT LEN(v)",
            "NUMERIC_OVERFLOW",
        ),
        (
            "rows",
            "LET k AS INTEGER = 65536\nLET v AS INTEGER[k][k][m - 2]\nPRINT LEN(v)",
            "ALLOCATION_TOO_LARGE",
        ),
        (
            "outside",
            "LET v AS INTEGER[n][m]\nPRINT v[1][m]",
            "INDEX_OUT_OF_BOUNDS",
        ),
        (
            "outside-row",
            "LET v AS INTEGER[n][m]\nv[n] = [1, 2]\nPRINT v",
            "INDEX_OUT_OF_BOUNDS",
        ),
    ] {
        stops(&format!("computed-impossible-{label}"), body, "", code);
    }
}

#[test]
fn vectors_are_compared_with_the_lengths_they_have() {
    prints(
        "computed-equality",
        "",
        "LET one AS INTEGER = 1
LET a AS INTEGER[n] = [1, 2, 3]
LET b AS INTEGER[n] = [1, 2, 3]
LET fixed AS INTEGER[3] = [1, 2, 4]
LET short AS INTEGER[one] = [1]
LET none AS INTEGER[one - 1]
PRINT a = b, a <> b, a = fixed, fixed = a, a = short, fixed = short, none = none, none = a
LET s AS STRING[m] = [\"a\" + \"b\", \"c\"]
LET t AS STRING[2] = [\"ab\", \"c\"]
PRINT s = t, t = s, s <> t
LET g AS INTEGER[n][m]
LET h AS INTEGER[3][m]
LET k AS INTEGER[n][n]
PRINT g = h, g = k
h[2][1] = 5
PRINT g = h",
        "TRUE FALSE FALSE FALSE FALSE FALSE TRUE FALSE\nTRUE TRUE FALSE\nTRUE FALSE\nFALSE\n",
    );
}
