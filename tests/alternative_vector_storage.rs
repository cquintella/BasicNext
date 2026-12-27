// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! By-value storage of vector members of alternative types.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use support::assert_all_print;

#[test]
fn a_binding_and_its_copy_keep_their_own_elements() {
    assert_all_print(
        "alternative-vector-binding",
        r"FUNCTION Copy(value AS INTEGER[2] OR NULL) AS INTEGER[2] OR NULL
    RETURN value
END FUNCTION

FUNCTION Start() AS VOID
    LET source AS INTEGER[2] = [1, 2]
    LET original AS INTEGER[2] OR NULL = [1, 2]
    LET held AS INTEGER[2] OR NULL = source
    source[0] = 7
    PRINT held = original
    LET copied AS INTEGER[2] OR NULL = held
    LET returned AS INTEGER[2] OR NULL = Copy(held)
    held = source
    PRINT copied = original, returned = original, held <> original
    copied = NULL
    PRINT copied IS NULL, returned = original
END FUNCTION
",
        "TRUE\nTRUE TRUE TRUE\nTRUE TRUE\n",
    );
}

#[test]
fn fields_keep_their_own_elements() {
    assert_all_print(
        "alternative-vector-fields",
        r"STRUCT Record
    item AS INTEGER[2] OR NULL = NULL
END STRUCT

CLASS Holder
    PUBLIC item AS INTEGER[2] OR NULL = NULL
    PUBLIC STATIC shared AS INTEGER[2] OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET source AS INTEGER[2] = [1, 2]
    LET original AS INTEGER[2] OR NULL = [1, 2]
    LET record AS Record
    LET holder AS Holder = NEW Holder()
    record.item = source
    holder.item = source
    Holder.shared = source
    source[0] = 7
    PRINT record.item = original, holder.item = original, Holder.shared = original
    LET copied AS Record = record
    record.item = source
    PRINT copied.item = original, record.item <> original
END FUNCTION
",
        "TRUE TRUE TRUE\nTRUE TRUE\n",
    );
}

#[test]
fn distinct_vector_members_keep_their_own_shapes() {
    assert_all_print(
        "alternative-vector-shapes",
        r"FUNCTION Copy(value AS INTEGER[2] OR STRING[3] OR NULL) AS INTEGER[2] OR STRING[3] OR NULL
    RETURN value
END FUNCTION

FUNCTION Start() AS VOID
    LET source AS STRING[3] = [STR(1), STR(2), STR(3)]
    LET expected AS INTEGER[2] OR STRING[3] OR NULL = [STR(1), STR(2), STR(3)]
    LET held AS INTEGER[2] OR STRING[3] OR NULL = source
    source[2] = STR(7)
    PRINT held = expected, Copy(held) = expected
    LET copied AS INTEGER[2] OR STRING[3] OR NULL = held
    LET numbers AS INTEGER[2] = [1, 2]
    held = numbers
    PRINT copied = expected, held <> expected
    held = NULL
    PRINT held IS NULL
END FUNCTION
",
        "TRUE TRUE\nTRUE TRUE\nTRUE\n",
    );
}

#[test]
fn replacing_and_destroying_fields_releases_their_vectors() {
    let label = "alternative-vector-field-ownership";
    let program = r"STRUCT Record
    item AS STRING[2] OR NULL = NULL
END STRUCT

CLASS Holder
    PUBLIC item AS STRING[2] OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET source AS STRING[2] = [STR(1), STR(2)]
    LET expected AS STRING[2] OR NULL = source
    LET record AS Record
    LET holder AS Holder = NEW Holder()
    record.item = source
    holder.item = source
    source[0] = STR(3)
    LET copied AS Record = record
    record.item = source
    holder.item = holder.item
    PRINT record.item <> expected, holder.item = expected, copied.item = expected
    record.item = NULL
    holder.item = NULL
END FUNCTION
";
    let expected = "TRUE TRUE TRUE\n";
    assert_all_print(label, program, expected);
    #[cfg(unix)]
    {
        use support::matrix::{Cell, leak_failures};
        let failures = leak_failures(
            &[Cell {
                name: label.to_owned(),
                source: program.to_owned(),
                expected: expected.to_owned(),
            }],
            label,
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
