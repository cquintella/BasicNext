// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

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
fn nullable_struct_bindings_keep_their_own_fields() {
    assert_all_print(
        "nullable-struct-copies",
        r"STRUCT Point
    x AS INTEGER = 0
    name AS STRING = STR(0)
END STRUCT

FUNCTION Start() AS VOID
    LET source AS Point = [1, STR(1)]
    LET expected AS Point = source
    LET stored AS Point OR NULL = source
    source.x = 2
    source.name = STR(2)
    PRINT stored = expected
    LET copied AS Point OR NULL = stored
    stored = source
    PRINT copied = expected, stored = source
    stored = NULL
    PRINT stored IS NULL, copied = expected
END FUNCTION
",
        "TRUE\nTRUE TRUE\nTRUE TRUE\n",
    );
}

#[test]
fn a_struct_is_a_member_alongside_error_or_integer() {
    assert_all_print(
        "struct-general-alternative",
        r#"STRUCT Point
    x AS INTEGER = 0
    name AS STRING = STR(0)
END STRUCT

FUNCTION Attempt(value AS Point, okay AS BOOLEAN) AS Point OR Error
    IF okay THEN
        RETURN value
    END IF
    RETURN NEW Error("T", 1, "op", "message", "cause")
END FUNCTION

FUNCTION Start() AS VOID
    LET source AS Point = [1, STR(1)]
    LET expected AS Point = source
    LET mayFail AS Point OR Error = Attempt(source, TRUE)
    LET mixed AS Point OR INTEGER OR NULL = source
    source.name = STR(2)
    PRINT mayFail = expected, mixed = expected
    mayFail = Attempt(source, FALSE)
    mixed = 9
    PRINT mayFail IS Error, mixed = 9
END FUNCTION
"#,
        "TRUE TRUE\nTRUE TRUE\n",
    );
}

#[test]
fn returned_structs_are_independent_across_calls() {
    let label = "alternative-struct-results";
    let program = r"STRUCT Point
    x AS INTEGER = 0
    name AS STRING = STR(0)
END STRUCT

FUNCTION Pick(n AS INTEGER) AS Point OR NULL
    IF n = 0 THEN
        RETURN NULL
    END IF
    LET local AS Point = [n, STR(n)]
    RETURN local
END FUNCTION

FUNCTION Pass(value AS Point OR NULL) AS Point OR NULL
    RETURN value
END FUNCTION

FUNCTION Mix(n AS INTEGER) AS Point OR INTEGER[2] OR NULL
    IF n = 0 THEN
        LET pair AS INTEGER[2] = [1, 2]
        RETURN pair
    END IF
    LET local AS Point = [n, STR(n)]
    RETURN local
END FUNCTION

FUNCTION Start() AS VOID
    LET first AS Point OR NULL = Pass(Pick(1))
    LET second AS Point OR NULL = Pass(Pick(2))
    LET expected AS Point = [1, STR(1)]
    LET callback AS FUNCTION(INTEGER) AS Point OR NULL = Pick
    PRINT first = expected, first <> second, callback(1) = expected
    FOR i AS INTEGER = 0 TO 2
        LET original AS Point OR INTEGER[2] OR NULL = Mix(i)
        LET copied AS Point OR INTEGER[2] OR NULL = original
        original = NULL
        PRINT copied <> original
    END FOR
END FUNCTION
";
    let expected = "TRUE TRUE TRUE\nTRUE\nTRUE\nTRUE\n";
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

#[test]
fn structural_fields_keep_and_release_their_own_copies() {
    let label = "alternative-struct-fields";
    let program = r#"STRUCT Point
    x AS INTEGER = 0
    name AS STRING = STR(0)
    labels AS STRING[2]
END STRUCT

STRUCT Record
    held AS Point OR NULL = NULL
END STRUCT

CLASS Holder
    PUBLIC held AS Point OR Error = NEW Error("T", 1, "op", "message", "cause")
    PUBLIC STATIC shared AS Point OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET source AS Point
    source.x = 1
    source.name = STR(1)
    source.labels = [STR(1), STR(2)]
    LET expected AS Point = source
    LET record AS Record
    LET object AS Holder = NEW Holder()
    record.held = source
    object.held = source
    Holder.shared = source
    source.name = STR(3)
    source.labels[0] = STR(3)
    PRINT record.held = expected, object.held = expected, Holder.shared = expected
    LET copied AS Record = record
    record.held = source
    object.held = object.held
    Holder.shared = source
    PRINT copied.held = expected, object.held = expected, Holder.shared = source
    object.held = NEW Error("T", 2, "op", "message", "cause")
    record.held = NULL
    Holder.shared = NULL
    PRINT record.held IS NULL, Holder.shared IS NULL
END FUNCTION
"#;
    let expected = "TRUE TRUE TRUE\nTRUE TRUE TRUE\nTRUE TRUE\n";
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
