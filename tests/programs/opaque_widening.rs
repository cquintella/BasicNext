// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Widening typed pointer members to `POINTER TO VOID`: every `IS` answers by
//! the element and the length of the allocation held.

use crate::support;

const PROGRAM: &str = r#"FUNCTION Pick(kind AS INTEGER) AS POINTER TO INTEGER[] OR POINTER TO FLOAT64[] OR NULL OR Error
    IF kind = 0 THEN
        RETURN NEW INTEGER[2]
    END IF
    IF kind = 1 THEN
        RETURN NEW FLOAT64[3]
    END IF
    IF kind = 2 THEN
        RETURN NULL
    END IF
    RETURN NEW Error("KIND", kind, "Pick", "no such kind", "kind")
END FUNCTION

FUNCTION Show(value AS POINTER TO VOID OR NULL OR Error) AS VOID
    PRINT value IS POINTER TO VOID, value IS POINTER TO INTEGER[], value IS POINTER TO INTEGER[2], value IS POINTER TO FLOAT64[], value IS NULL, value IS Error
END FUNCTION

FUNCTION Start() AS VOID
    LET region AS POINTER TO INTEGER[] OR NULL = NEW INTEGER[2]
    region[1] = 8
    LET opaque AS POINTER TO VOID OR NULL OR Error = region
    Show(opaque)
    IF opaque IS POINTER TO VOID AS held THEN
        LET back AS POINTER TO INTEGER[] = held
        PRINT LEN(held), LEN(back), back[1]
    END IF
    LET missing AS POINTER TO INTEGER[] OR NULL = NULL
    Show(missing)
    LET untyped AS POINTER TO VOID OR NULL = NEW FLOAT64[3]
    Show(untyped)
    LET untypedNull AS POINTER TO VOID OR NULL = NULL
    Show(untypedNull)
    FOR kind AS INTEGER = 0 TO 3
        Show(Pick(kind))
    END FOR
    LET fixed AS POINTER TO INTEGER[2] = NEW INTEGER[2]
    Show(fixed)
    FOR kind AS INTEGER = 0 TO 1
        LET mixed AS POINTER TO INTEGER[] OR POINTER TO VOID OR NULL OR Error = Pick(kind)
        PRINT mixed IS POINTER TO VOID, mixed IS POINTER TO INTEGER[], mixed IS POINTER TO INTEGER[2], mixed IS POINTER TO FLOAT64[], mixed IS POINTER TO FLOAT64[3]
    END FOR
END FUNCTION
"#;

const OUTPUT: &str = "\
TRUE TRUE TRUE FALSE FALSE FALSE
2 2 8
FALSE FALSE FALSE FALSE TRUE FALSE
TRUE FALSE FALSE TRUE FALSE FALSE
FALSE FALSE FALSE FALSE TRUE FALSE
TRUE TRUE TRUE FALSE FALSE FALSE
TRUE FALSE FALSE TRUE FALSE FALSE
FALSE FALSE FALSE FALSE TRUE FALSE
FALSE FALSE FALSE FALSE FALSE TRUE
TRUE TRUE TRUE FALSE FALSE FALSE
TRUE TRUE TRUE FALSE FALSE
TRUE FALSE FALSE TRUE TRUE
";

#[test]
fn opaque_widening_keeps_the_allocation_tests() {
    support::assert_all_print("opaque-widening", PROGRAM, OUTPUT);
}
