// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Alternatives with a vector of computed dimensions (0.7.md, "Vectors") and
//! the tests of a vector of any length (0.7.md, "Testing a vector").

use super::computed_dimensions::{prints, start, stops};
use super::support::{self, TestDir};

/// Checks that `bni check` reports `code`, and nothing worse, for `program`.
pub(crate) fn refuses(label: &str, program: &str, code: &str) {
    let directory = TestDir::new(label).expect("scratch directory");
    let source = directory.join("program.bn");
    std::fs::write(&source, program).expect("write the program");
    let output = support::bni()
        .arg("check")
        .arg(&source)
        .output()
        .expect("run bni");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{label} was accepted: {text}");
    assert!(text.contains(&format!("error[{code}]")), "{label}: {text}");
}

#[test]
fn a_test_of_any_length_answers_by_the_element_type() {
    prints(
        "is-open",
        "FUNCTION Open(v AS INTEGER[]) AS BOOLEAN\n    RETURN v IS INTEGER[]\nEND FUNCTION\n\n",
        "LET x AS INTEGER[5]
LET z AS BOOLEAN = x IS INTEGER[]
LET none AS INTEGER[0]
LET c AS INTEGER[n]
LET g AS INTEGER[n][2]
PRINT z, none IS INTEGER[], c IS INTEGER[], g IS INTEGER[][2], Open(c), x IS INTEGER[5]
LET a AS INTEGER[2] OR NULL = NULL
LET b AS INTEGER[n] OR STRING = \"text\"
PRINT a IS INTEGER[], a IS NOT INTEGER[], b IS INTEGER[], b IS STRING
a = [1, 2]
b = [4, 5, 6]
PRINT a IS INTEGER[], a IS INTEGER[2], b IS INTEGER[], b IS STRING
IF b IS INTEGER[] THEN
    PRINT LEN(b), b[2]
END IF
IF a IS INTEGER[] AS held THEN
    a = NULL
    PRINT held, a
END IF",
        "TRUE TRUE TRUE TRUE TRUE TRUE\nFALSE TRUE FALSE TRUE\nTRUE TRUE TRUE FALSE\n3 6\n\
         [1, 2] NULL\n",
    );
}

#[test]
fn a_test_against_another_dimension_is_refused() {
    for (label, body) in [
        ("element", "LET x AS INTEGER[5]\nPRINT x IS STRING[]"),
        ("rank", "LET x AS INTEGER[5]\nPRINT x IS INTEGER[][2]"),
        ("scalar", "LET x AS INTEGER = 1\nPRINT x IS INTEGER[]"),
        ("literal", "LET x AS INTEGER[n]\nPRINT x IS INTEGER[3]"),
        (
            "alternative",
            "LET x AS INTEGER[n] OR NULL = NULL\nPRINT x IS INTEGER[3]",
        ),
        ("row", "LET x AS INTEGER[n][m]\nPRINT x IS INTEGER[][2]"),
        (
            "region",
            "LET x AS INTEGER[n] OR NULL = NULL\nPRINT x IS POINTER TO INTEGER",
        ),
    ] {
        refuses(
            &format!("is-refused-{label}"),
            &start(body),
            "INVALID_ALTERNATIVE_USE",
        );
    }
}

#[test]
fn an_alternative_keeps_a_copy_of_its_vector() {
    prints(
        "held-copy",
        "",
        "LET held AS INTEGER[m] OR NULL = NULL
LET grid AS NULL OR INTEGER[m][2] = NULL
LET words AS STRING[m] OR Error = [\"a\" + \"b\", \"c\"]
FOR i = 1 TO 4
    LET t AS INTEGER[m] = [i, i * 10]
    LET g AS INTEGER[m][2] = [[i, i * 10], [i, i * 10]]
    IF i = 1 THEN
        held = t
        grid = g
        words = [\"w\" + STR(i), \"x\"]
    END IF
    t[0] = 99
END FOR
PRINT held, grid, words
LET other AS INTEGER[m] OR NULL = held
FOR i = 1 TO 3
    other = held
    held = held
    IF held IS INTEGER[] THEN
        held = [held[1], held[0]]
    END IF
END FOR
PRINT held, other, held = other, held IS NULL
LET fixed AS INTEGER[2] OR NULL = [10, 1]
PRINT held = fixed, fixed = held, other = fixed
held = NULL
PRINT held, other",
        "[1, 10] [[1, 10], [1, 10]] [w1, x]\n[10, 1] [1, 10] FALSE FALSE\nTRUE TRUE FALSE\nNULL [1, 10]\n",
    );
}

#[test]
fn a_loop_visits_the_vector_its_alternative_had() {
    prints(
        "held-loop",
        "",
        "LET held AS INTEGER[m] OR NULL = [1, 2]
IF held IS INTEGER[] THEN
    FOR EACH x IN held
        FOR i = 1 TO 3
            held = [x * 100, i]
        END FOR
        PRINT x
    END FOR
END IF
PRINT held
IF held IS INTEGER[] AS kept THEN
    FOR i = 1 TO 3
        held = [i, i]
    END FOR
    PRINT kept, held
END IF",
        "1\n2\n[200, 3]\n[200, 3] [3, 3]\n",
    );
}

#[test]
fn an_alternative_releases_the_elements_it_replaces() {
    prints(
        "held-objects",
        "CLASS Box
    PUBLIC n AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS

STRUCT Pair
    a AS INTEGER
    s AS STRING
END STRUCT

",
        "LET held AS Box[1] OR Box = NEW Box(0)
LET boxes AS Box[m - 1] OR NULL = NULL
LET pairs AS Pair[m] OR INTEGER = 1
FOR i = 1 TO 3
    boxes = [NEW Box(i)]
    LET made AS Pair[2] = [[i, \"p\" + STR(i)], [0, \"q\"]]
    pairs = made
END FOR
IF boxes IS Box[] THEN
    PRINT \"last\", boxes[0].n
END IF
IF pairs IS Pair[] THEN
    PRINT pairs[0].a, pairs[0].s, LEN(pairs)
END IF
boxes = NULL
PRINT \"done\"",
        "end 1\nend 2\nlast 3\n3 p3 2\nend 3\ndone\nend 0\n",
    );
}

#[test]
fn an_alternative_compares_the_dimensions_it_declared() {
    for (label, body, printed) in [
        (
            "initial",
            "LET h AS INTEGER[m] OR NULL = [1, 2, 3]\nPRINT h",
            "",
        ),
        (
            "assigned",
            "LET h AS INTEGER[m] OR NULL = NULL\nm = 3\nh = [1, 2]\nPRINT h\nh = [1, 2, 3]\nPRINT h",
            "[1, 2]\n",
        ),
        (
            "row",
            "LET h AS INTEGER[m][n] OR NULL = NULL\nLET g AS INTEGER[2][2]\nh = g\nPRINT h",
            "",
        ),
        (
            "second",
            "LET h AS INTEGER[m] OR STRING[n] = [1, 2]\nPRINT h\nh = [\"a\", \"b\"]\nPRINT h",
            "[1, 2]\n",
        ),
        (
            "alternative",
            "LET h AS INTEGER[m] OR NULL = NULL\nLET k AS INTEGER[n] OR NULL = [1, 2, 3]\nh = k\nPRINT h",
            "",
        ),
    ] {
        let label = format!("held-other-{label}");
        stops(&label, body, printed, "VECTOR_LENGTH_MISMATCH");
    }
    stops(
        "held-negative",
        "LET h AS INTEGER[m - 5] OR NULL = [1]\nPRINT h",
        "",
        "INVALID_VECTOR_DIMENSION",
    );
}

#[test]
fn an_empty_vector_keeps_the_member_it_is() {
    prints(
        "held-empty",
        "",
        "LET words AS STRING[0]
LET fixed AS INTEGER[0] OR STRING[0] = words
PRINT fixed IS INTEGER[0], fixed IS STRING[0], fixed IS INTEGER[], fixed IS STRING[]
LET ints AS INTEGER[n - 3]
LET held AS INTEGER[n - 3] OR STRING[1] = ints
held = held
PRINT held IS INTEGER[], held IS STRING[1], held
held = [\"a\" + \"b\"]
held = held
PRINT held IS INTEGER[], held IS STRING[1], held
LET none AS INTEGER[0]
LET grid AS INTEGER[m][0] OR STRING[0] = [none, none]
PRINT grid IS INTEGER[][0], grid IS STRING[0], grid",
        "FALSE TRUE FALSE TRUE\nTRUE FALSE []\nFALSE TRUE [ab]\nTRUE FALSE [[], []]\n",
    );
    stops(
        "held-empty-other",
        "LET ints AS INTEGER[0]
LET from AS INTEGER[0] OR STRING[1] = ints
LET held AS INTEGER[n] OR STRING[1] = [1, 2, 3]
held = from
PRINT held",
        "",
        "VECTOR_LENGTH_MISMATCH",
    );
}

/// An element written through the test of an alternative is that of the
/// binding, and not of the vector the alternative was made from.
#[test]
fn a_narrowed_element_is_written_at_any_dimension() {
    prints(
        "narrowed-element",
        "",
        "LET a AS INTEGER[2] = [1, 2]
LET fixed AS INTEGER[2] OR NULL = a
IF fixed IS INTEGER[2] THEN
    fixed[0] = 99
    PRINT fixed[0], fixed[1], a[0]
END IF
LET b AS INTEGER[m + 1] = [1, 2, 3]
LET computed AS INTEGER[m + 1] OR NULL = b
IF computed IS INTEGER[] THEN
    computed[1] = 50
    PRINT computed[1], b[1], LEN(computed)
END IF
LET c AS INTEGER[2][2] = [[1, 2], [3, 4]]
LET rows AS INTEGER[2][2] OR STRING = c
IF rows IS INTEGER[2][2] THEN
    rows[1][0] = 7
    rows[0] = [8, 9]
    PRINT rows[1][0], rows[0][1], c[1][0]
END IF
LET grid AS INTEGER[m][2] OR STRING = c
IF grid IS STRING THEN
    PRINT grid
ELSE
    grid[1][1] = 60
    grid[0] = [7, 8]
    PRINT grid[1][1], grid[0][0], c[1][1]
END IF",
        "99 2 1\n50 2 3\n7 9 3\n60 7 4\n",
    );
}

/// The object, the text and the `STRUCT` replaced end once.
#[test]
fn a_narrowed_element_releases_what_it_replaces() {
    prints(
        "narrowed-element-objects",
        "CLASS Box
    PUBLIC n AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS

STRUCT Pair
    a AS INTEGER
    s AS STRING
END STRUCT

",
        "LET texts AS STRING[2] OR NULL = [\"a\", \"b\"]
LET boxes AS Box[2] OR STRING = [NEW Box(1), NEW Box(2)]
LET loose AS Box[m] OR NULL = [NEW Box(5), NEW Box(6)]
LET made AS Pair[2] = [[1, \"p\"], [2, \"q\"]]
LET one AS Pair = [5, \"c\"]
LET pairs AS Pair[2] OR NULL = made
IF texts IS STRING[2] THEN
    texts[0] = \"x\" + texts[1]
    PRINT texts[0], texts[1]
END IF
IF boxes IS Box[2] THEN
    boxes[0] = NEW Box(3)
    PRINT boxes[0].n
END IF
IF loose IS Box[] THEN
    loose[1] = NEW Box(7)
    PRINT loose[1].n
END IF
IF pairs IS Pair[2] THEN
    pairs[1] = one
    pairs[0].a = 9
    PRINT pairs[0].a, pairs[1].a, pairs[1].s, made[0].a
END IF
boxes = \"\"
loose = NULL
PRINT \"done\"",
        "xb b\nend 1\n3\nend 6\n7\n9 5 c 1\nend 3\nend 2\nend 5\nend 7\ndone\n",
    );
}

/// The alternative may hold another vector: the one it holds is the one
/// written, and its length is the bound.
#[test]
fn a_narrowed_element_is_checked_against_the_vector_held() {
    prints(
        "narrowed-element-lengths",
        "",
        "LET v AS INTEGER[2] OR STRING[3] = [1, 2]
FOR i = 1 TO 2
    IF v IS STRING[3] THEN
        v[2] = \"z\"
        PRINT v[2]
    ELSE
        v[1] = 20
        PRINT v[1]
    END IF
    v = [\"a\", \"b\", \"c\"]
END FOR",
        "20\nz\n",
    );
    stops(
        "narrowed-element-bound",
        "LET v AS INTEGER[2] OR NULL = [1, 2]
IF v IS INTEGER[2] THEN
    v[m] = 1
END IF",
        "",
        "INDEX_OUT_OF_BOUNDS",
    );
}

/// A vector and a region in one alternative: the store goes to the one held.
#[test]
fn a_narrowed_element_of_a_vector_or_a_region_goes_to_the_one_held() {
    prints(
        "narrowed-element-region",
        "",
        "LET a AS INTEGER[2] = [1, 2]
LET r AS POINTER TO INTEGER[] = NEW INTEGER[n]
LET x AS INTEGER[2] OR POINTER TO INTEGER[] = a
IF x IS INTEGER[2] THEN
    x[0] = 4
    PRINT x[0], a[0]
END IF
x = r
IF x IS POINTER TO INTEGER[] THEN
    x[2] = 8
    PRINT x[2], r[2]
END IF",
        "4 1\n8 8\n",
    );
    stops(
        "narrowed-element-empty",
        "LET none AS INTEGER[m - 2] = []
LET x AS INTEGER[m - 2] OR POINTER TO INTEGER[] = none
IF x IS INTEGER[] THEN
    x[0] = 1
END IF",
        "",
        "INDEX_OUT_OF_BOUNDS",
    );
}
