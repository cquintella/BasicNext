// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The end of an object ends what its fields hold, once (0.7.md, "Zero strong
//! → destructor"): the storage of a vector, that of the vectors inside its
//! elements, and that of a `STRUCT` or a vector in an alternative.

use super::support;

#[cfg(unix)]
use support::matrix::leak_failures;
use support::{
    TestDir,
    matrix::{Cell, run_three_mode_matrix},
};

const DECLARATIONS: &str = "STRUCT Point
    PUBLIC x AS INTEGER
    PUBLIC y AS INTEGER
END STRUCT

STRUCT Bag
    PUBLIC items AS INTEGER[2]
END STRUCT

STRUCT Named
    PUBLIC items AS INTEGER[2]
    PUBLIC name AS STRING
END STRUCT

STRUCT Deep
    PUBLIC points AS Point[2]
    PUBLIC bag AS Bag OR NULL = NULL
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

/// A program that makes and ends three objects with a field `v` declared as
/// `field`: more than one, so that no address left in a register or in a frame
/// hides a leak. `body` runs with each object, `h`.
fn cell(field: &str, body: &str, each: &str) -> Cell {
    Cell {
        name: field.to_owned(),
        source: format!(
            "{DECLARATIONS}
CLASS Holder
    PUBLIC v AS {field}
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Use() AS VOID
    LET h AS Holder = NEW Holder()
{body}END FUNCTION

FUNCTION Start() AS VOID
    FOR i AS INTEGER = 1 TO 3
        Use()
    END FOR
END FUNCTION
"
        ),
        expected: each.repeat(3),
    }
}

fn check(label: &str, cells: &[Cell]) {
    let directory = TestDir::new(label).expect("create test directory");
    run_three_mode_matrix(cells, &directory, &[], &[], &[]);
    #[cfg(unix)]
    {
        let failures = leak_failures(cells, &format!("{label}-asan"));
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// A vector, for each kind of element: with and without references, with and
/// without a vector of its own.
#[test]
fn the_end_of_an_object_ends_its_vectors() {
    check(
        "vector-field-leak",
        &[
            cell("INTEGER[2]", "    PRINT h.v\n", "[0, 0]\n"),
            cell(
                "STRING[2]",
                "    h.v[1] = \"a\" + (1 AS STRING)\n    PRINT h.v\n",
                "[, a1]\n",
            ),
            cell(
                "Tag[2] = [NEW Tag(1), NEW Tag(2)]",
                "    PRINT h.v[1].n\n",
                "2\nend 1\nend 2\n",
            ),
            cell("Point[2]", "    h.v[1].y = 7\n    PRINT h.v[1].y\n", "7\n"),
            cell(
                "Point[2][2]",
                "    h.v[1][0].y = 7\n    PRINT h.v[1][0].y\n",
                "7\n",
            ),
            cell(
                "Bag[2]",
                "    h.v[1].items[0] = 7\n    PRINT h.v[1].items\n",
                "[7, 0]\n",
            ),
            cell(
                "Named[2]",
                "    h.v[1].name = \"a\" + (1 AS STRING)\n    PRINT h.v[1].name, h.v[1].items\n",
                "a1 [0, 0]\n",
            ),
        ],
    );
}

/// A field replaced twice and then ended with its object: each value ends once.
#[test]
fn a_replaced_vector_ends_once() {
    let twice = |local: &str, shown: &str| format!("{local}    h.v = g\n    h.v = g\n{shown}");
    check(
        "vector-field-leak-replaced",
        &[
            cell(
                "Point[2]",
                &twice(
                    "    LET g AS Point[2]\n    g[1].y = 7\n",
                    "    PRINT h.v[1].y\n",
                ),
                "7\n",
            ),
            cell(
                "Bag[2]",
                &twice("    LET g AS Bag[2]\n", "    PRINT h.v[1].items\n"),
                "[0, 0]\n",
            ),
            cell(
                "Named[2]",
                &twice(
                    "    LET g AS Named[2]\n    g[1].name = \"a\" + (1 AS STRING)\n",
                    "    PRINT h.v[1].name\n",
                ),
                "a1\n",
            ),
            cell(
                "Point[2][2]",
                "    LET g AS Point[2]\n    g[1].y = 7\n    h.v[1] = g\n    h.v[1] = g\n    PRINT h.v[1][1].y\n",
                "7\n",
            ),
        ],
    );
}

/// An alternative that holds a `STRUCT` or a vector.
#[test]
fn the_end_of_an_object_ends_its_alternatives() {
    let stored = |local: &str| format!("{local}    h.v = g\n    h.v = g\n    PRINT \"stored\"\n");
    let named = "    LET g AS Named\n    g.name = \"a\" + (1 AS STRING)\n";
    check(
        "vector-field-leak-alternative",
        &[
            cell("Bag OR NULL = NULL", "    PRINT \"null\"\n", "null\n"),
            cell(
                "Point OR NULL = NULL",
                &stored("    LET g AS Point\n"),
                "stored\n",
            ),
            cell(
                "Bag OR NULL = NULL",
                &stored("    LET g AS Bag\n"),
                "stored\n",
            ),
            cell("Named OR NULL = NULL", &stored(named), "stored\n"),
            cell("Named OR INTEGER = 0", &stored(named), "stored\n"),
            cell(
                "INTEGER[2] OR NULL = NULL",
                &stored("    LET g AS INTEGER[2]\n"),
                "stored\n",
            ),
            cell(
                "STRING[2] OR NULL = NULL",
                &stored("    LET g AS STRING[2]\n    g[1] = \"a\" + (1 AS STRING)\n"),
                "stored\n",
            ),
        ],
    );
}

/// A `STRUCT` field whose own fields hold them, and the fields of a base class.
#[test]
fn the_end_of_an_object_ends_what_it_holds_at_any_depth() {
    let deep =
        "    LET g AS Bag\n    h.v.bag = g\n    h.v.points[1].y = 7\n    PRINT h.v.points[1].y\n";
    let derived = |declaration: &str| Cell {
        name: format!("a derived class, {declaration}"),
        source: format!(
            "{DECLARATIONS}
CLASS Base
    PUBLIC v AS {declaration}
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Derived EXTENDS Base
    PUBLIC w AS {declaration}
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER()
    END FUNCTION
END CLASS

FUNCTION Use() AS VOID
    LET b AS Base = NEW Derived()
    PRINT LEN(b.v)
END FUNCTION

FUNCTION Start() AS VOID
    FOR i AS INTEGER = 1 TO 3
        Use()
    END FOR
END FUNCTION
"
        ),
        expected: "2\n".repeat(3),
    };
    check(
        "vector-field-leak-depth",
        &[
            cell("Deep", deep, "7\n"),
            cell(
                "Deep[2]",
                "    LET g AS Bag\n    h.v[1].bag = g\n    h.v[1].points[1].y = 7\n    PRINT h.v[1].points[1].y\n",
                "7\n",
            ),
            derived("Point[2]"),
            derived("Bag[2]"),
            derived("Named[2]"),
        ],
    );
}

/// A store through the test of an alternative ends what it replaces, in the
/// storage of the local that holds the alternative.
#[test]
fn a_store_through_an_alternative_ends_what_it_replaces() {
    let narrowed = |name: &str, body: &str, each: &str| Cell {
        name: name.to_owned(),
        source: format!(
            "{DECLARATIONS}
FUNCTION Use(n AS INTEGER) AS VOID
{body}END FUNCTION

FUNCTION Start() AS VOID
    FOR i AS INTEGER = 1 TO 3
        Use(2)
    END FOR
END FUNCTION
"
        ),
        expected: each.repeat(3),
    };
    check(
        "vector-narrowed-store",
        &[
            narrowed(
                "STRING[2] OR NULL",
                "    LET v AS STRING[2] OR NULL = [\"a\" + STR(n), \"b\"]
    IF v IS STRING[2] THEN
        v[0] = \"c\" + STR(n)
        v[0] = v[0] + \"d\"
        PRINT v[0]
    END IF
",
                "c2d\n",
            ),
            narrowed(
                "Tag[n] OR NULL",
                "    LET v AS Tag[n] OR NULL = [NEW Tag(1), NEW Tag(2)]
    IF v IS Tag[] THEN
        v[1] = NEW Tag(3)
    END IF
    PRINT \"out\"
",
                "end 2\nout\nend 1\nend 3\n",
            ),
            narrowed(
                "Named[2] OR STRING",
                "    LET made AS Named[2]
    LET one AS Named = [[5, 6], \"n\" + STR(n)]
    LET v AS Named[2] OR STRING = made
    IF v IS Named[2] THEN
        v[1] = one
        v[1] = one
        PRINT v[1].name, v[1].items[1]
    END IF
",
                "n2 6\n",
            ),
            narrowed(
                "INTEGER[n][2] OR STRING",
                "    LET v AS INTEGER[n][2] OR STRING = [[1, 2], [3, 4]]
    IF v IS STRING THEN
        PRINT v
    ELSE
        v[1] = [7, 8]
        v[1][0] = 9
        PRINT v[1][0], v[1][1]
    END IF
",
                "9 8\n",
            ),
        ],
    );
}
