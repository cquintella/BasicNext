// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A function that returns a `STRUCT` gives its objects away once: those in a
//! vector field end with the last value that holds them, on both backends.

#![allow(
    unreachable_pub,
    unused_macros,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

/// The program of `body`, where each `Tag` prints its name when it ends and
/// `Tags` holds two of them in a field of type `field`.
fn prints(field: &str, body: &str, expected: &str) {
    let (open, close) = if field.contains("][") {
        ("[[", "]]")
    } else {
        ("[", "]")
    };
    let source = format!(
        r#"CLASS Tag
    PUBLIC name AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "end " + SELF.name
    END FUNCTION
END CLASS
STRUCT Tags
    cells AS {field} = {open}NEW Tag("a"), NEW Tag("b"){close}
END STRUCT
FUNCTION Make() AS Tags
    LET tags AS Tags
    RETURN tags
END FUNCTION
STRUCT Outer
    inner AS Tags
END STRUCT
CLASS Box
    PUBLIC tags AS Tags
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Get() AS Tags
        RETURN SELF.tags
    END FUNCTION
END CLASS
FUNCTION Pass(tags AS Tags) AS Tags
    RETURN tags
END FUNCTION
FUNCTION Again() AS Tags
    RETURN Make()
END FUNCTION
FUNCTION Wrapped() AS Outer
    LET outer AS Outer
    RETURN outer
END FUNCTION
FUNCTION Inside(outer AS Outer) AS INTEGER
    RETURN LEN(outer.inner.cells)
END FUNCTION
FUNCTION Count(tags AS Tags) AS INTEGER
    RETURN LEN(tags.cells)
END FUNCTION
FUNCTION Start() AS VOID
{body}
    PRINT "last"
END FUNCTION
"#
    );
    support::dual_parity(&source, Some(expected));
}

/// Runs `body` with the objects in a vector and in a matrix.
fn both(body: &str, expected: &str) {
    for field in ["Tag[2]", "Tag[1][2]"] {
        prints(field, body, expected);
    }
}

#[test]
fn a_returned_struct_ends_its_objects_with_its_binding() {
    both(
        "    LET tags AS Tags = Make()\n    PRINT LEN(tags.cells) > 0",
        "TRUE\nlast\nend a\nend b\n",
    );
}

#[test]
fn a_returned_struct_replaces_the_objects_of_a_binding() {
    both(
        "    LET tags AS Tags\n    tags = Make()\n    PRINT LEN(tags.cells) > 0",
        "end a\nend b\nTRUE\nlast\nend a\nend b\n",
    );
}

#[test]
fn a_returned_struct_that_is_an_argument_ends_with_the_statement() {
    both("    PRINT Count(Make()) > 0", "TRUE\nend a\nend b\nlast\n");
}

#[test]
fn a_returned_struct_that_nobody_keeps_ends_at_once() {
    both("    Make()", "end a\nend b\nlast\n");
}

#[test]
fn every_turn_of_a_loop_ends_the_objects_it_received() {
    both(
        "    FOR turn AS INTEGER = 1 TO 2\n        LET tags AS Tags = Make()\n        PRINT turn, LEN(tags.cells) > 0\n    END FOR",
        "1 TRUE\nend a\nend b\n2 TRUE\nend a\nend b\nlast\n",
    );
}

#[test]
fn a_field_a_parameter_a_result_and_a_nested_struct_are_returned_once() {
    for (declaration, value) in [
        (
            "LET box AS Box = NEW Box()\n    LET kept AS Tags = box.Get()",
            "LEN(kept.cells)",
        ),
        (
            "LET tags AS Tags\n    LET kept AS Tags = Pass(tags)",
            "LEN(kept.cells)",
        ),
        ("LET kept AS Tags = Again()", "LEN(kept.cells)"),
        ("LET outer AS Outer = Wrapped()", "Inside(outer)"),
    ] {
        both(
            &format!("    {declaration}\n    PRINT {value} > 0"),
            "TRUE\nlast\nend a\nend b\n",
        );
    }
}
