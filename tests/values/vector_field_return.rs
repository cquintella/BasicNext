// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A value that holds a vector is a copy of what its place held when it was
//! read (0.7.md, "Values and copies"): a `RETURN` gives it whole although the
//! objects of the function end first, and an argument keeps it although a later
//! one changes the place.

use super::support;

#[cfg(unix)]
use support::matrix::{leak_failures, sanitizer_failures};
use support::{
    TestDir,
    matrix::{Cell, run_three_mode_matrix},
};

const TAG: &str = "CLASS Tag
    PUBLIC n AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS
";

/// A class whose field `v` is declared as `field`.
fn holder(field: &str) -> String {
    format!(
        "CLASS Holder\n    PUBLIC v AS {field}\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n"
    )
}

/// A program whose `Make`, of the result type `result`, returns `returned`
/// after `before`, and whose `Start` runs `shown`.
fn returning(
    name: &str,
    declarations: &str,
    result: &str,
    before: &str,
    returned: &str,
    shown: &str,
    expected: &str,
) -> Cell {
    Cell {
        name: name.to_owned(),
        source: format!(
            "{declarations}\nFUNCTION Make() AS {result}\n{before}    RETURN {returned}\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n{shown}END FUNCTION\n"
        ),
        expected: expected.to_owned(),
    }
}

const LOCAL: &str = "    LET h AS Holder = NEW Holder()\n";
const PRINTED: &str = "    PRINT Make()\n";
const NARROWED: &str = "    LET m AS INTEGER[2] OR NULL = Make()\n    IF m IS INTEGER[2] THEN\n        PRINT m\n    END IF\n";

fn check(label: &str, cells: &[Cell]) {
    let directory = TestDir::new(label).expect("create test directory");
    run_three_mode_matrix(cells, &directory, &[], &[], &[]);
}

/// The vector itself, for each number of dimensions and kind of element.
#[test]
fn a_returned_vector_field_outlives_its_object() {
    let field = |name: &str, field: &str, result: &str, expected: &str| {
        returning(
            name,
            &holder(field),
            result,
            LOCAL,
            "h.v",
            PRINTED,
            expected,
        )
    };
    let cells = [
        field(
            "INTEGER",
            "INTEGER[2] = [11, 22]",
            "INTEGER[2]",
            "[11, 22]\n",
        ),
        field(
            "INTEGER of two dimensions",
            "INTEGER[2][2] = [[1, 2], [3, 4]]",
            "INTEGER[2][2]",
            "[[1, 2], [3, 4]]\n",
        ),
        field(
            "STRING",
            "STRING[2] = [\"a\" + \"1\", \"b\" + \"2\"]",
            "STRING[2]",
            "[a1, b2]\n",
        ),
        field(
            "STRING of two dimensions",
            "STRING[2][1] = [[\"a\" + \"1\"], [\"b\" + \"2\"]]",
            "STRING[2][1]",
            "[[a1], [b2]]\n",
        ),
        field("no elements", "INTEGER[0]", "INTEGER[0]", "[]\n"),
        returning(
            "objects, each released once",
            &format!("{TAG}\n{}", holder("Tag[2] = [NEW Tag(1), NEW Tag(2)]")),
            "Tag[2]",
            LOCAL,
            "h.v",
            "    LET tags AS Tag[2] = Make()\n    PRINT tags[0].n, tags[1].n\n",
            "1 2\nend 1\nend 2\n",
        ),
        returning(
            "a row",
            &holder("INTEGER[2][2] = [[1, 2], [3, 4]]"),
            "INTEGER[2]",
            LOCAL,
            "h.v[1]",
            PRINTED,
            "[3, 4]\n",
        ),
    ];
    check("vector-field-return", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "vector-field-return-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// A `STRUCT` and an alternative that hold a vector, and one inside the other.
#[test]
fn a_returned_value_that_holds_a_vector_outlives_its_object() {
    let vector = holder("INTEGER[2] = [11, 22]");
    let alternative = holder("INTEGER[2] OR NULL = [11, 22]");
    let bag = format!(
        "STRUCT Bag\n    items AS INTEGER[2] = [11, 22]\nEND STRUCT\n\n{}",
        holder("Bag")
    );
    let choice = format!(
        "STRUCT Bag\n    m AS INTEGER[2] OR NULL = [11, 22]\nEND STRUCT\n\n{}",
        holder("Bag")
    );
    let result = "INTEGER[2] OR NULL";
    let cells = [
        returning(
            "a field as an alternative",
            &vector,
            result,
            LOCAL,
            "h.v",
            NARROWED,
            "[11, 22]\n",
        ),
        returning(
            "an alternative field",
            &alternative,
            result,
            LOCAL,
            "h.v",
            NARROWED,
            "[11, 22]\n",
        ),
        returning(
            "a STRUCT field",
            &bag,
            "Bag",
            LOCAL,
            "h.v",
            "    LET bag AS Bag = Make()\n    PRINT bag.items\n",
            "[11, 22]\n",
        ),
        returning(
            "a vector of a STRUCT field",
            &bag,
            "INTEGER[2]",
            LOCAL,
            "h.v.items",
            PRINTED,
            "[11, 22]\n",
        ),
        returning(
            "a STRUCT field with an alternative",
            &choice,
            "Bag",
            LOCAL,
            "h.v",
            "    LET bag AS Bag = Make()\n    LET m AS INTEGER[2] OR NULL = bag.m\n    IF m IS INTEGER[2] THEN\n        PRINT m\n    END IF\n",
            "[11, 22]\n",
        ),
        returning(
            "an alternative of a STRUCT field",
            &choice,
            result,
            LOCAL,
            "h.v.m",
            NARROWED,
            "[11, 22]\n",
        ),
    ];
    check("vector-holder-return", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "vector-holder-return-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// The object that ends is a temporary of the `RETURN`, an element that a loop
/// visits, or a narrowed local.
#[test]
fn a_returned_vector_outlives_every_kind_of_owner() {
    let vector = holder("INTEGER[2] = [11, 22]");
    let made =
        format!("{vector}\nFUNCTION Other() AS Holder\n    RETURN NEW Holder()\nEND FUNCTION\n");
    let result = "INTEGER[2]";
    let cells = [
        returning(
            "a new object",
            &vector,
            result,
            "",
            "NEW Holder().v",
            PRINTED,
            "[11, 22]\n",
        ),
        returning(
            "the result of a call",
            &made,
            result,
            "",
            "Other().v",
            PRINTED,
            "[11, 22]\n",
        ),
        returning(
            "an element of a loop",
            &vector,
            result,
            "    LET all AS Holder[2] = [NEW Holder(), NEW Holder()]\n    FOR EACH h IN all\n        RETURN h.v\n    END FOR\n",
            "[0, 0]",
            PRINTED,
            "[11, 22]\n",
        ),
        returning(
            "a narrowed local",
            &vector,
            result,
            "    LET o AS Holder OR NULL = NEW Holder()\n    IF o IS Holder THEN\n        RETURN o.v\n    END IF\n",
            "[0, 0]",
            PRINTED,
            "[11, 22]\n",
        ),
    ];
    check("vector-owner-return", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "vector-owner-return-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// The value is read before the locals end: a `DESTRUCTOR` that changes the
/// `STATIC` does not change what the `RETURN` read.
#[test]
fn a_returned_static_is_what_it_held_before_a_destructor() {
    let declarations = "CLASS Keep
    PUBLIC STATIC v AS INTEGER[2] = [11, 22]
    PUBLIC STATIC m AS INTEGER[2] OR NULL = [11, 22]
END CLASS

CLASS Change
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        Keep.v = [77, 88]
        Keep.m = [77, 88]
    END FUNCTION
END CLASS
";
    let local = "    LET change AS Change = NEW Change()\n";
    let cells = [
        returning(
            "a vector",
            declarations,
            "INTEGER[2]",
            local,
            "Keep.v",
            PRINTED,
            "[11, 22]\n",
        ),
        returning(
            "an alternative",
            declarations,
            "INTEGER[2] OR NULL",
            local,
            "Keep.m",
            NARROWED,
            "[11, 22]\n",
        ),
    ];
    check("vector-static-return", &cells);
    #[cfg(unix)]
    {
        let failures = sanitizer_failures(&cells, "vector-static-return-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// A later argument replaces the field that an earlier one read.
#[test]
fn an_argument_that_holds_a_vector_is_what_was_read() {
    let taking = |name: &str, field: &str, value: &str, parameter: &str, shown: &str| Cell {
        name: name.to_owned(),
        source: format!(
            "{}\nFUNCTION Swap(h AS Holder) AS INTEGER\n    h.v = {value}\n    RETURN 1\nEND FUNCTION\n\nFUNCTION Take(p AS {parameter}, k AS INTEGER) AS VOID\n{shown}END FUNCTION\n\nFUNCTION Start() AS VOID\n    LET h AS Holder = NEW Holder()\n    Take(h.v, Swap(h))\nEND FUNCTION\n",
            holder(field)
        ),
        expected: "[11, 22]\n".to_owned(),
    };
    let narrowed = "    IF p IS INTEGER[2] THEN\n        PRINT p\n    END IF\n";
    let cells = [
        taking(
            "a vector",
            "INTEGER[2] = [11, 22]",
            "[77, 88]",
            "INTEGER[2]",
            "    PRINT p\n",
        ),
        taking(
            "an alternative",
            "INTEGER[2] OR NULL = [11, 22]",
            "[77, 88]",
            "INTEGER[2] OR NULL",
            narrowed,
        ),
        taking(
            "an alternative that becomes NULL",
            "INTEGER[2] OR NULL = [11, 22]",
            "NULL",
            "INTEGER[2] OR NULL",
            narrowed,
        ),
    ];
    check("vector-argument", &cells);
    #[cfg(unix)]
    {
        let failures = leak_failures(&cells, "vector-argument-asan");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
