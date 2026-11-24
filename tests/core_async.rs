// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![allow(
    clippy::uninlined_format_args,
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[allow(dead_code, reason = "shared test support includes unused helpers")]
mod support;

use bn_frontend::{lexer::lex, parser::parse, semantic::analyze};

#[test]
fn core_async_and_await_without_bndispatch_match_across_backends() {
    let source = r#"IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION DoubleInt(n AS INTEGER) AS INTEGER OR Error
    RETURN n * 2
END FUNCTION

ASYNC FUNCTION Greet(name AS STRING) AS STRING OR Error
    RETURN "hi " + name
END FUNCTION

ASYNC FUNCTION FailTask() AS INTEGER OR Error
    LET f AS FS.File OR Error = FS.Open("/nonexistent-core-async-task-file", 0)
    IF f IS Error THEN
        RETURN f
    END IF
    RETURN 0
END FUNCTION

ASYNC FUNCTION CheckBool(flag AS BOOLEAN, x AS FLOAT) AS BOOLEAN OR Error
    RETURN flag AND x > 1.0
END FUNCTION

ASYNC FUNCTION Quiet() AS VOID OR Error
    RETURN
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t1 AS Task OR Error = ASYNC DoubleInt(21)
    IF t1 IS Error THEN
        RETURN t1
    END IF
    LET r1 AS INTEGER OR Error = AWAIT t1(5000)
    IF r1 IS Error THEN
        RETURN r1
    END IF
    PRINT r1
    // Replay AWAIT must return the same stored value.
    LET r1_again AS INTEGER OR Error = AWAIT t1(5000)
    IF r1_again IS Error THEN
        RETURN r1_again
    END IF
    PRINT r1_again

    LET t2 AS Task OR Error = ASYNC Greet("bn")
    IF t2 IS Error THEN
        RETURN t2
    END IF
    LET r2 AS STRING OR Error = AWAIT t2(5000)
    IF r2 IS Error THEN
        RETURN r2
    END IF
    PRINT r2

    LET t3 AS Task OR Error = ASYNC FailTask()
    IF t3 IS Error THEN
        RETURN t3
    END IF
    LET r3 AS INTEGER OR Error = AWAIT t3(5000)
    IF r3 IS Error THEN
        PRINT "ERR"
    END IF

    LET t4 AS Task OR Error = ASYNC CheckBool(TRUE, 2.5)
    IF t4 IS Error THEN
        RETURN t4
    END IF
    LET r4 AS BOOLEAN OR Error = AWAIT t4(5000)
    IF r4 IS Error THEN
        RETURN r4
    END IF
    PRINT r4

    LET t5 AS Task OR Error = ASYNC Quiet()
    IF t5 IS Error THEN
        RETURN t5
    END IF
    LET r5 AS VOID OR Error = AWAIT t5(5000)
    IF r5 IS Error THEN
        RETURN r5
    END IF
    PRINT "DONE"
END FUNCTION
"#;
    assert_dual_parity!(source, "42\n42\nhi bn\nERR\nTRUE\nDONE\n");
}

#[test]
fn core_async_rejects_invalid_surface_uses() {
    let cases = [
        (
            "new Task",
            "FUNCTION Start() AS VOID\nLET t AS Task = NEW Task()\nEND FUNCTION\n",
        ),
        (
            "uninitialized Task",
            "FUNCTION Start() AS VOID\nLET t AS Task\nEND FUNCTION\n",
        ),
        (
            "non-call ASYNC",
            "FUNCTION Start() AS VOID\nLET x AS INTEGER = 1\nLET t AS Task OR Error = ASYNC x\nEND FUNCTION\n",
        ),
        (
            "await non-task",
            "FUNCTION Start() AS VOID\nLET x AS INTEGER = 1\nLET r AS INTEGER OR Error = AWAIT x(1000)\nEND FUNCTION\n",
        ),
        (
            "await timeout zero",
            "ASYNC FUNCTION Work() AS INTEGER OR Error\nRETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID OR Error\nLET t AS Task OR Error = ASYNC Work()\nIF t IS Error THEN\nRETURN t\nEND IF\nLET r AS INTEGER OR Error = AWAIT t(0)\nEND FUNCTION\n",
        ),
    ];
    for (label, source) in cases {
        let file = bn_source::SourceFile::new(label, source);
        let parsed = lex(&file).and_then(|tokens| parse(&tokens));
        let Ok(program) = parsed else {
            // Syntax rejection is valid for non-call ASYNC.
            continue;
        };
        assert!(
            analyze(&program).is_err(),
            "{label} should be rejected statically"
        );
    }
}
