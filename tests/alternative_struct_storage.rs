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

#[test]
fn b543_struct_alternative_task_static_cleanup() {
    let label = "b543-struct-alternative-task";
    let program = r#"STRUCT Entry
    name AS STRING = ""
    at AS INTEGER[2]
END STRUCT

CLASS EntryHolder
    PUBLIC STATIC shared AS Entry OR NULL = NULL

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

ASYNC FUNCTION TaskStaticAlternative() AS INTEGER OR Error
    LET local AS Entry
    local.name = "t" + "ask"
    local.at = [7, 8]
    EntryHolder.shared = local
    LET held AS Entry OR NULL = EntryHolder.shared
    IF held IS Entry THEN
        RETURN held.at[0] + held.at[1]
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    LET work AS Task OR Error = ASYNC(TaskStaticAlternative)
    IF work IS Task THEN
        LET total AS INTEGER OR Error = AWAIT(work, 5000)
        IF total IS INTEGER THEN
            PRINT total
        END IF
    END IF
END FUNCTION
"#;
    let expected = "15\n";
    assert_all_print(label, program, expected);
    #[cfg(unix)]
    {
        use support::matrix::{Cell, sanitizer_failures};
        let failures = sanitizer_failures(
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

const B543_STRUCT_ALTERNATIVE_PROGRAM: &str = r#"STRUCT Counter
    n AS INTEGER = 1
END STRUCT

STRUCT Entry
    name AS STRING = ""
    at AS INTEGER[2]
END STRUCT

STRUCT BoxedEntry
    item AS Entry
END STRUCT

CLASS EntryHolder
    PUBLIC item AS Entry

    PUBLIC FUNCTION CONSTRUCTOR(initial AS Entry)
        SELF.item = initial
    END FUNCTION
END CLASS

FUNCTION MakeEntry(prefix AS STRING, first AS INTEGER, second AS INTEGER) AS Entry
    LET made AS Entry
    made.name = prefix + "-made"
    made.at = [first, second]
    RETURN made
END FUNCTION

FUNCTION StoreFromParameter(param AS Entry) AS STRING
    LET got AS Entry OR NULL = param
    IF got IS Entry THEN
        RETURN got.name + ":" + STR(got.at[0])
    END IF
    RETURN "missing"
END FUNCTION

FUNCTION ReceiveAlternative(alt AS Entry OR NULL, tag AS STRING) AS STRING
    IF alt IS Entry THEN
        RETURN tag + ":" + alt.name + ":" + STR(alt.at[1])
    END IF
    RETURN tag + ":null"
END FUNCTION

FUNCTION PassThrough(alt AS Entry OR NULL) AS Entry OR NULL
    RETURN alt
END FUNCTION

FUNCTION Start() AS VOID
    LET p AS Counter
    LET gotCounter AS Counter OR NULL = p
    p.n = 2
    IF gotCounter IS Counter THEN
        PRINT gotCounter.n
    END IF

    LET e AS Entry
    e.name = "q" + "r"
    e.at = [10, 20]
    LET fromLocal AS Entry OR NULL = e
    LET fromLocalOrError AS Entry OR Error = e
    e.name = "mutated"
    e.at[0] = 99
    PRINT e.at[0]
    IF fromLocal IS Entry THEN
        PRINT fromLocal.name, fromLocal.at[0], fromLocal.at[1]
    END IF
    IF fromLocalOrError IS Entry THEN
        PRINT fromLocalOrError.name, fromLocalOrError.at[0]
    END IF

    LET boxed AS BoxedEntry
    boxed.item = MakeEntry("sf", 30, 40)
    LET fromStructField AS Entry OR NULL = boxed.item
    boxed.item.name = "sf-mutated"
    boxed.item.at[0] = 88
    IF fromStructField IS Entry THEN
        PRINT fromStructField.name, fromStructField.at[0]
    END IF

    LET holder AS EntryHolder = NEW EntryHolder(MakeEntry("cf", 50, 60))
    LET fromClassField AS Entry OR NULL = holder.item
    holder.item.name = "cf-mutated"
    holder.item.at[0] = 77
    IF fromClassField IS Entry THEN
        PRINT fromClassField.name, fromClassField.at[0]
    END IF

    LET fromCall AS Entry OR NULL = MakeEntry("cr", 70, 80)
    IF fromCall IS Entry THEN
        PRINT fromCall.name, fromCall.at[0], fromCall.at[1]
    END IF

    LET passed AS Entry OR NULL = PassThrough(fromCall)
    IF passed IS Entry THEN
        PRINT passed.name, passed.at[0]
    END IF

    FOR i AS INTEGER = 0 TO 2
        LET looped AS Entry OR NULL = MakeEntry(STR(i), i, i + 1)
        IF looped IS Entry THEN
            PRINT looped.name, looped.at[1]
        END IF
    END FOR

    PRINT StoreFromParameter(MakeEntry("pr", 11, 12))
    PRINT ReceiveAlternative(fromCall, "alt")
    PRINT ReceiveAlternative(NULL, "nil")
END FUNCTION
"#;

#[test]
fn b543_struct_alternative_copy_and_release() {
    let label = "b543-struct-alternative";
    let expected = "\
1
99
qr 10 20
qr 10
sf-made 30
cf-made 50
cr-made 70 80
cr-made 70
0-made 1
1-made 2
2-made 3
pr-made:11
alt:cr-made:80
nil:null
";
    assert_all_print(label, B543_STRUCT_ALTERNATIVE_PROGRAM, expected);
    #[cfg(unix)]
    {
        use support::matrix::{Cell, leak_failures};
        let failures = leak_failures(
            &[Cell {
                name: label.to_owned(),
                source: B543_STRUCT_ALTERNATIVE_PROGRAM.to_owned(),
                expected: expected.to_owned(),
            }],
            label,
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
