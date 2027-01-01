// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Alternatives with several vectors of one element type, which differ in
//! their dimensions (0.7.md, "Testing a vector"). In each program, `n` is 3.

use super::computed_dimensions::{prints, stops};
use super::vector_alternatives::refuses;

const TYPES: &str = "CLASS Box
    PUBLIC id AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(value AS INTEGER)
        SELF.id = value
    END FUNCTION
END CLASS

STRUCT Point
    x AS INTEGER
    label AS STRING
END STRUCT

";

#[test]
fn a_literal_length_tells_the_member() {
    prints(
        "same-element-lengths",
        "",
        "LET two AS INTEGER[2] = [1, 2]
LET v AS INTEGER[2] OR INTEGER[3] OR NULL = two
PRINT v IS INTEGER[2], v IS INTEGER[3], v IS INTEGER[], v IS NULL
v = [7, 8, 9]
PRINT v IS INTEGER[2], v IS INTEGER[3], v IS INTEGER[], v IS NULL
LET w AS INTEGER[2] OR INTEGER[3] OR NULL = v
IF v IS INTEGER[3] THEN
    v[2] = 10
    PRINT LEN(v), v[2], v
END IF
PRINT w
v = NULL
PRINT v IS INTEGER[2], v IS INTEGER[3], v IS INTEGER[], v IS NULL",
        "TRUE FALSE TRUE FALSE\nFALSE TRUE TRUE FALSE\n3 10 [7, 8, 10]\n[7, 8, 9]\n\
         FALSE FALSE FALSE TRUE\n",
    );
}

#[test]
fn rows_and_rank_tell_the_member() {
    prints(
        "same-element-rank",
        "",
        "LET g AS INTEGER[2][3] OR INTEGER[3][2] OR INTEGER[6] = [[1, 2, 3], [4, 5, 6]]
PRINT g IS INTEGER[2][3], g IS INTEGER[3][2], g IS INTEGER[][3], g IS INTEGER[][2], g IS INTEGER[6]
g = [[1, 2], [3, 4], [5, 6]]
PRINT g IS INTEGER[2][3], g IS INTEGER[3][2], g IS INTEGER[][3], g IS INTEGER[][2], g IS INTEGER[6]
IF g IS INTEGER[3][2] THEN
    g[2][1] = 60
    PRINT g[2][1], g
END IF
g = [1, 2, 3, 4, 5, 6]
PRINT g IS INTEGER[2][3], g IS INTEGER[3][2], g IS INTEGER[6], g IS INTEGER[]",
        "TRUE FALSE TRUE FALSE FALSE\nFALSE TRUE FALSE TRUE FALSE\n\
         60 [[1, 2], [3, 4], [5, 60]]\nFALSE FALSE TRUE TRUE\n",
    );
}

#[test]
fn a_vector_without_elements_is_one_member_only() {
    prints(
        "same-element-empty",
        "",
        "LET none AS INTEGER[0]
LET v AS INTEGER[0] OR INTEGER[0][2] = none
PRINT v IS INTEGER[0], v IS INTEGER[0][2]
LET rows AS INTEGER[0][2]
v = rows
PRINT v IS INTEGER[0], v IS INTEGER[0][2]",
        "TRUE FALSE\nFALSE TRUE\n",
    );
}

#[test]
fn a_computed_length_is_never_a_literal_one() {
    prints(
        "same-element-computed",
        "FUNCTION Open(p AS INTEGER[], n AS INTEGER) AS VOID
    LET v AS INTEGER[3] OR INTEGER[n] = p
    PRINT v IS INTEGER[3], v IS INTEGER[]
END FUNCTION

",
        "LET c AS INTEGER[n] = [1, 2, 3]
LET v AS INTEGER[3] OR INTEGER[n] OR NULL = c
PRINT v IS INTEGER[3], v IS INTEGER[], v
LET fixed AS INTEGER[3] = [4, 5, 6]
v = fixed
PRINT v IS INTEGER[3], v IS INTEGER[], v
v = c
PRINT v IS INTEGER[3]
Open(fixed, 3)
Open(c, 3)
LET u AS INTEGER[2] OR INTEGER[n] = fixed
PRINT u IS INTEGER[2], u
u = [8, 9]
PRINT u IS INTEGER[2], u",
        "FALSE TRUE [1, 2, 3]\nTRUE TRUE [4, 5, 6]\nFALSE\nFALSE TRUE\nFALSE TRUE\n\
         FALSE [4, 5, 6]\nTRUE [8, 9]\n",
    );
}

#[test]
fn an_alternative_goes_into_the_member_that_takes_it() {
    prints(
        "same-element-widen",
        "",
        "LET a AS INTEGER[3] OR NULL = [1, 2, 3]
LET v AS INTEGER[2] OR INTEGER[3] OR NULL = a
PRINT v IS INTEGER[2], v IS INTEGER[3], v
LET w AS INTEGER[2] OR INTEGER[n] OR NULL = v
PRINT w IS INTEGER[2], w IS INTEGER[], w
v = [5, 6]
w = v
PRINT w IS INTEGER[2], w IS INTEGER[], w
v = NULL
w = v
PRINT w IS INTEGER[2], w IS NULL
LET single AS INTEGER[n] OR NULL = a
PRINT single IS INTEGER[], single
IF single IS INTEGER[] THEN
    single[0] = 11
END IF
PRINT single, a",
        "FALSE TRUE [1, 2, 3]\nFALSE TRUE [1, 2, 3]\nTRUE TRUE [5, 6]\nFALSE TRUE\n\
         TRUE [1, 2, 3]\n[11, 2, 3] [1, 2, 3]\n",
    );
}

#[test]
fn a_computed_member_checks_only_the_vector_it_receives() {
    stops(
        "same-element-check",
        "LET v AS INTEGER[2] OR INTEGER[n] = [1, 2]
PRINT v
LET four AS INTEGER[4] OR NULL = [1, 2, 3, 4]
v = [1, 2, 3, 4]
PRINT v",
        "[1, 2]\n",
        "VECTOR_LENGTH_MISMATCH",
    );
    stops(
        "same-element-check-alternative",
        "LET four AS INTEGER[4] OR NULL = [1, 2, 3, 4]
LET v AS INTEGER[2] OR INTEGER[n] OR NULL = NULL
PRINT v
v = four
PRINT v",
        "NULL\n",
        "VECTOR_LENGTH_MISMATCH",
    );
}

#[test]
fn equality_compares_the_member_and_the_elements() {
    prints(
        "same-element-equality",
        "",
        "LET c AS INTEGER[n] = [1, 2, 3]
LET v AS INTEGER[3] OR INTEGER[n] = c
LET w AS INTEGER[3] OR INTEGER[n] = [1, 2, 3]
LET fixed AS INTEGER[3] = [1, 2, 3]
PRINT v = w, v <> w, v = c, w = c, v = fixed, w = fixed
LET a AS INTEGER[2] OR INTEGER[3] = [1, 2]
LET b AS INTEGER[2] OR INTEGER[3] = [1, 2, 3]
PRINT a = b, b = fixed, a <> b
a = [1, 2, 3]
PRINT a = b
a = [1, 2, 4]
PRINT a = b
LET p AS INTEGER[3] OR NULL = fixed
LET q AS INTEGER[n] OR NULL = c
PRINT p = q, q = p",
        "FALSE TRUE TRUE FALSE FALSE TRUE\nFALSE TRUE TRUE\nTRUE\nFALSE\nTRUE TRUE\n",
    );
}

#[test]
fn an_alternative_of_vectors_is_any_vector_that_takes_them() {
    prints(
        "same-element-open",
        "FUNCTION Sum(p AS INTEGER[]) AS INTEGER
    LET total AS INTEGER = 0
    FOR EACH x IN p
        total = total + x
    END FOR
    RETURN total
END FUNCTION

",
        "LET v AS INTEGER[2] OR INTEGER[3] OR NULL = [1, 2, 3]
IF v IS INTEGER[] THEN
    PRINT Sum(v)
    LET c AS INTEGER[n] = v
    c[0] = 10
    PRINT Sum(c), v = c, v
END IF
LET a AS INTEGER[2] OR INTEGER[3] = [4, 5]
PRINT Sum(a)
a = [4, 5, 6]
LET d AS INTEGER[n] = a
PRINT Sum(d), a = d",
        "6\n15 FALSE [1, 2, 3]\n9\n15 TRUE\n",
    );
    stops(
        "same-element-open-length",
        "LET a AS INTEGER[2] OR INTEGER[3] = [4, 5]
PRINT a
LET c AS INTEGER[n] = a
PRINT c",
        "[4, 5]\n",
        "VECTOR_LENGTH_MISMATCH",
    );
}

#[test]
fn elements_of_each_kind_are_kept() {
    prints(
        "same-element-kinds",
        TYPES,
        "LET s AS STRING[1] OR STRING[2] OR NULL = [\"a\" + STR(n), \"b\"]
PRINT s IS STRING[1], s IS STRING[2], s
IF s IS STRING[2] THEN
    s[1] = \"c\" + STR(n)
END IF
LET t AS STRING[1] OR STRING[2] OR NULL = s
s = [\"d\" + STR(n)]
PRINT s IS STRING[1], s, t
LET o AS Box[1] OR Box[2] = [NEW Box(1), NEW Box(2)]
IF o IS Box[2] THEN
    PRINT o[1].id
    o[0] = NEW Box(5)
    PRINT o[0].id
END IF
o = [NEW Box(7)]
PRINT o IS Box[1], o IS Box[2]
LET one AS Point[1] = [[1, \"p\" + STR(n)]]
LET r AS Point[1] OR Point[2] = one
PRINT r IS Point[1], r IS Point[2]
IF r IS Point[1] THEN
    r[0].label = \"q\" + STR(n)
    PRINT r[0].label
END IF",
        "FALSE TRUE [a3, b]\nTRUE [d3] [a3, c3]\n2\n5\nTRUE FALSE\nTRUE FALSE\nq3\n",
    );
}

#[test]
fn the_member_survives_calls_fields_and_statics() {
    prints(
        "same-element-places",
        "CLASS Holder
    PUBLIC STATIC last AS INTEGER[2] OR INTEGER[3] OR NULL = NULL
    PUBLIC v AS INTEGER[2] OR INTEGER[3] = [0, 0]
    PUBLIC FUNCTION CONSTRUCTOR(start AS INTEGER[2] OR INTEGER[3])
        SELF.v = start
    END FUNCTION
    PUBLIC FUNCTION Keep(next AS INTEGER[2] OR INTEGER[3]) AS INTEGER[2] OR INTEGER[3]
        LET old AS INTEGER[2] OR INTEGER[3] = SELF.v
        SELF.v = next
        Holder.last = old
        RETURN old
    END FUNCTION
END CLASS

FUNCTION Pick(long AS BOOLEAN) AS INTEGER[2] OR INTEGER[3] OR NULL
    LET two AS INTEGER[2] = [1, 2]
    IF long THEN
        RETURN [1, 2, 3]
    END IF
    RETURN two
END FUNCTION

FUNCTION Show(v AS INTEGER[2] OR INTEGER[3] OR NULL) AS VOID
    PRINT v IS INTEGER[2], v IS INTEGER[3], v
END FUNCTION

",
        "Show(Pick(TRUE))
Show(Pick(FALSE))
LET three AS INTEGER[3] = [7, 8, 9]
Show(three)
LET h AS Holder = NEW Holder(three)
Show(h.v)
Show(h.Keep([5, 6]))
Show(h.v)
Show(Holder.last)
IF h.v IS INTEGER[2] AS held THEN
    PRINT held[1]
END IF",
        "FALSE TRUE [1, 2, 3]\nTRUE FALSE [1, 2]\nFALSE TRUE [7, 8, 9]\nFALSE TRUE [7, 8, 9]\n\
         FALSE TRUE [7, 8, 9]\nTRUE FALSE [5, 6]\nFALSE TRUE [7, 8, 9]\n6\n",
    );
}

#[test]
fn rows_of_literal_lengths_go_into_computed_ones() {
    prints(
        "same-element-computed-rows",
        "",
        "LET fixed AS STRING[3][2] = [[\"a\", \"b\"], [\"c\", \"d\"], [\"e\", \"f\" + STR(m)]]
LET v AS STRING[2] OR STRING[n][2] OR STRING[m][n] = fixed
PRINT v IS STRING[2], v IS STRING[][2], v
IF v IS STRING[][2] THEN
    PRINT LEN(v), v[2][1]
    v[2][1] = \"z\" + STR(n)
END IF
PRINT v, fixed = v
LET w AS STRING[2] OR STRING[3][2] = fixed
LET u AS STRING[2] OR STRING[n][2] = w
IF u IS STRING[][2] THEN
    u[0][0] = \"u\" + STR(n)
END IF
PRINT u, w, u = w",
        "FALSE TRUE [[a, b], [c, d], [e, f2]]\n6 f2\n[[a, b], [c, d], [e, z3]] FALSE\n\
         [[u3, b], [c, d], [e, f2]] [[a, b], [c, d], [e, f2]] FALSE\n",
    );
}

#[test]
fn each_kind_of_call_gives_the_member() {
    prints(
        "same-element-calls",
        "INTERFACE Shape
    FUNCTION Take(v AS INTEGER[2] OR INTEGER[3]) AS VOID
END INTERFACE

CLASS Base IMPLEMENTS Shape
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Take(v AS INTEGER[2] OR INTEGER[3]) AS VOID
        PRINT \"base\", v IS INTEGER[2], v IS INTEGER[3]
    END FUNCTION
END CLASS

CLASS Child EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Take(v AS INTEGER[2] OR INTEGER[3]) AS VOID
        PRINT \"child\", v IS INTEGER[2], v IS INTEGER[3]
        SUPER.Take([1, 2])
    END FUNCTION
    PUBLIC STATIC FUNCTION Of(v AS INTEGER[2] OR INTEGER[3]) AS VOID
        PRINT \"static\", v IS INTEGER[2], v IS INTEGER[3]
    END FUNCTION
END CLASS

CLASS Heir EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

FUNCTION Use(s AS Shape) AS VOID
    s.Take([4, 5, 6])
END FUNCTION

FUNCTION Free(v AS INTEGER[2] OR INTEGER[3]) AS VOID
    PRINT \"free\", v IS INTEGER[2], v IS INTEGER[3]
END FUNCTION

",
        "Use(NEW Base())
Use(NEW Child())
LET heir AS Heir = NEW Heir()
heir.Take([1, 2, 3])
Child.Of([1, 2, 3])
LET f AS FUNCTION(INTEGER[2] OR INTEGER[3]) AS VOID = Free
f([1, 2, 3])",
        "base FALSE TRUE\nchild FALSE TRUE\nbase TRUE FALSE\nbase FALSE TRUE\n\
         static FALSE TRUE\nfree FALSE TRUE\n",
    );
}

#[test]
fn a_loop_changes_the_member_it_keeps() {
    prints(
        "same-element-loop",
        "",
        "LET v AS STRING[1] OR STRING[2] OR STRING[n] = [\"x\"]
FOR i = 1 TO 6
    LET long AS STRING[n] = [STR(i), \"-\", STR(i)]
    IF i % 3 = 0 THEN
        v = long
    ELSE IF i % 3 = 1 THEN
        v = [STR(i), \"two\"]
    ELSE
        v = [STR(i)]
    END IF
    PRINT v IS STRING[1], v IS STRING[2], v
END FOR",
        "FALSE TRUE [1, two]\nTRUE FALSE [2]\nFALSE FALSE [3, -, 3]\n\
         FALSE TRUE [4, two]\nTRUE FALSE [5]\nFALSE FALSE [6, -, 6]\n",
    );
}

#[test]
fn a_vector_that_no_member_takes_is_refused() {
    let program = |body: &str| {
        format!(
            "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 3\n    LET c AS INTEGER[n]\n    {body}\nEND FUNCTION\n"
        )
    };
    for (label, body) in [
        (
            "same-element-other-length",
            "LET v AS INTEGER[2] OR INTEGER[3] = [1]",
        ),
        (
            "same-element-computed-source",
            "LET v AS INTEGER[2] OR INTEGER[3] = c",
        ),
        (
            "same-element-twice",
            "LET v AS INTEGER[n] OR INTEGER[n] = c",
        ),
    ] {
        refuses(label, &program(body), "TYPE_MISMATCH");
    }
}

#[test]
fn the_first_dimension_that_differs_decides_between_two_members() {
    prints(
        "same-element-first-dimension",
        "",
        "LET rows AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]
LET a AS INTEGER[2][n] OR INTEGER[m][3] = rows
LET b AS INTEGER[m][3] OR INTEGER[2][n] = rows
PRINT a IS INTEGER[][3], b IS INTEGER[][3], a, b
LET computed AS INTEGER[m][3] = rows
a = computed
b = computed
PRINT a IS INTEGER[][3], b IS INTEGER[][3], a, b
LET cube AS INTEGER[2][3][1] = [[[1], [2], [3]], [[4], [5], [6]]]
LET one AS INTEGER = 1
LET c AS INTEGER[2][n][one] OR INTEGER[m][3][1] = cube
LET d AS INTEGER[m][3][1] OR INTEGER[2][n][one] = cube
PRINT c IS INTEGER[][3][1], d IS INTEGER[][3][1], c, d",
        "FALSE FALSE [[1, 2, 3], [4, 5, 6]] [[1, 2, 3], [4, 5, 6]]\n\
         TRUE TRUE [[1, 2, 3], [4, 5, 6]] [[1, 2, 3], [4, 5, 6]]\n\
         FALSE FALSE [[[1], [2], [3]], [[4], [5], [6]]] [[[1], [2], [3]], [[4], [5], [6]]]\n",
    );
}
