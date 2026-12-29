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
    LET t1 AS Task OR Error = ASYNC(DoubleInt, 21)
    IF t1 IS Error THEN
        RETURN t1
    END IF
    LET r1 AS INTEGER OR Error = AWAIT(t1, 5000)
    IF r1 IS Error THEN
        RETURN r1
    END IF
    PRINT r1
    // Replay AWAIT must return the same stored value.
    LET r1_again AS INTEGER OR Error = AWAIT(t1, 5000)
    IF r1_again IS Error THEN
        RETURN r1_again
    END IF
    PRINT r1_again

    LET t2 AS Task OR Error = ASYNC(Greet, "bn")
    IF t2 IS Error THEN
        RETURN t2
    END IF
    LET r2 AS STRING OR Error = AWAIT(t2, 5000)
    IF r2 IS Error THEN
        RETURN r2
    END IF
    PRINT r2

    LET t3 AS Task OR Error = ASYNC(FailTask)
    IF t3 IS Error THEN
        RETURN t3
    END IF
    LET r3 AS INTEGER OR Error = AWAIT(t3, 5000)
    IF r3 IS Error THEN
        PRINT "ERR"
    END IF

    LET t4 AS Task OR Error = ASYNC(CheckBool, TRUE, 2.5)
    IF t4 IS Error THEN
        RETURN t4
    END IF
    LET r4 AS BOOLEAN OR Error = AWAIT(t4, 5000)
    IF r4 IS Error THEN
        RETURN r4
    END IF
    PRINT r4

    LET t5 AS Task OR Error = ASYNC(Quiet)
    IF t5 IS Error THEN
        RETURN t5
    END IF
    LET r5 AS VOID OR Error = AWAIT(t5, 5000)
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
            "FUNCTION Start() AS VOID\nLET x AS INTEGER = 1\nLET r AS INTEGER OR Error = AWAIT(x, 1000)\nEND FUNCTION\n",
        ),
        (
            "await timeout zero",
            "ASYNC FUNCTION Work() AS INTEGER OR Error\nRETURN 1\nEND FUNCTION\nFUNCTION Start() AS VOID OR Error\nLET t AS Task OR Error = ASYNC(Work)\nIF t IS Error THEN\nRETURN t\nEND IF\nLET r AS INTEGER OR Error = AWAIT(t, 0)\nEND FUNCTION\n",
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

#[test]
fn core_async_concurrent_fan_out_and_reverse_await_match_across_backends() {
    let source = r#"IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Compute(n AS INTEGER) AS INTEGER OR Error
    LET acc AS INTEGER = 0
    FOR i AS INTEGER = 1 TO n
        acc = acc + i
    END FOR
    RETURN acc
END FUNCTION

ASYNC FUNCTION Tag(prefix AS STRING, suffix AS STRING) AS STRING OR Error
    RETURN prefix + "-" + suffix
END FUNCTION

ASYNC FUNCTION MaybeFail(fail AS BOOLEAN) AS INTEGER OR Error
    IF fail THEN
        LET f AS FS.File OR Error = FS.Open("/nonexistent-core-async-fanout-file", 0)
        IF f IS Error THEN
            RETURN f
        END IF
    END IF
    RETURN 99
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t1 AS Task OR Error = ASYNC(Compute, 10)
    LET t2 AS Task OR Error = ASYNC(Compute, 20)
    LET t3 AS Task OR Error = ASYNC(Tag, "worker", "3")
    LET t4 AS Task OR Error = ASYNC(MaybeFail, TRUE)
    LET t5 AS Task OR Error = ASYNC(MaybeFail, FALSE)
    IF t1 IS Error OR t2 IS Error OR t3 IS Error OR t4 IS Error OR t5 IS Error THEN
        PRINT "SUBMIT_ERR"
        RETURN
    END IF

    // Await in reverse order to exercise concurrent completion channels.
    LET r5 AS INTEGER OR Error = AWAIT(t5, 5000)
    LET r4 AS INTEGER OR Error = AWAIT(t4, 5000)
    LET r3 AS STRING OR Error = AWAIT(t3, 5000)
    LET r2 AS INTEGER OR Error = AWAIT(t2, 5000)
    LET r1 AS INTEGER OR Error = AWAIT(t1, 5000)

    IF r5 IS INTEGER THEN
        PRINT r5
    END IF
    IF r4 IS Error THEN
        PRINT "FAIL4"
    END IF
    IF r3 IS STRING THEN
        PRINT r3
    END IF
    IF r2 IS INTEGER THEN
        PRINT r2
    END IF
    IF r1 IS INTEGER THEN
        PRINT r1
    END IF
END FUNCTION
"#;
    assert_dual_parity!(source, "99\nFAIL4\nworker-3\n210\n55\n");
}

#[test]
fn core_async_worker_local_arc_objects_and_error_paths_clean_up_on_both_backends() {
    let source = r#"IMPORT HOST.FileSystem AS FS

CLASS Box
    PUBLIC label AS STRING

    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.label = text
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        SELF.label = ""
    END FUNCTION
END CLASS

ASYNC FUNCTION UseArc(fail AS BOOLEAN) AS STRING OR Error
    LET b1 AS Box = NEW Box("alpha")
    LET b2 AS Box = NEW Box("beta")
    IF fail THEN
        LET f AS FS.File OR Error = FS.Open("/nonexistent-core-async-arc-file", 0)
        IF f IS Error THEN
            RETURN f
        END IF
    END IF
    RETURN b1.label + ":" + b2.label
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET ok_task AS Task OR Error = ASYNC(UseArc, FALSE)
    LET err_task AS Task OR Error = ASYNC(UseArc, TRUE)
    IF ok_task IS Error OR err_task IS Error THEN
        PRINT "SUBMIT_ERR"
        RETURN
    END IF
    LET r_ok AS STRING OR Error = AWAIT(ok_task, 5000)
    LET r_err AS STRING OR Error = AWAIT(err_task, 5000)
    IF r_ok IS STRING THEN
        PRINT r_ok
    END IF
    IF r_err IS Error THEN
        PRINT "ARC_ERR"
    END IF
END FUNCTION
"#;
    assert_dual_parity!(source, "alpha:beta\nARC_ERR\n");
}

#[test]
fn core_async_await_timeout_returns_typed_error_then_completes_on_both_backends() {
    // The task ends only after the timeout came: a late thread changes nothing.
    let directory = support::TestDir::new("await-timeout").expect("create the signal folder");
    let folder = directory.path().display().to_string().replace('\\', "/");
    let source = r#"IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION AfterSignal(path AS STRING) AS INTEGER OR Error
    LET seen AS BOOLEAN = FALSE
    WHILE NOT seen
        LET exists AS BOOLEAN OR Error = FS.Exists(path)
        IF exists IS Error THEN
            RETURN exists
        END IF
        seen = exists
    END WHILE
    RETURN 123
END FUNCTION

FUNCTION Start() AS VOID OR Error
    // The other backend left its signal in the same folder.
    LET path AS STRING = "FOLDER/signal"
    LET taken AS BOOLEAN OR Error = FS.Exists(path)
    IF taken IS Error THEN
        RETURN taken
    END IF
    IF taken THEN
        path = path + "-2"
    END IF
    LET t AS Task OR Error = ASYNC(AfterSignal, path)
    IF t IS Error THEN
        RETURN t
    END IF
    LET first AS INTEGER OR Error = AWAIT(t, 15)
    IF first IS Error THEN
        PRINT "TIMED_OUT", first.Domain, first.Code
    ELSE
        PRINT "TOO_FAST"
    END IF
    LET signal AS FS.File OR Error = FS.Open(path, FS.WRITE)
    IF signal IS Error THEN
        RETURN signal
    END IF
    LET closed AS VOID OR Error = signal.Close()
    IF closed IS Error THEN
        RETURN closed
    END IF
    LET second AS INTEGER OR Error = AWAIT(t, 5000)
    IF second IS INTEGER THEN
        PRINT second
    ELSE
        PRINT "SECOND_ERR"
    END IF
END FUNCTION
"#
    .replace("FOLDER", &folder);
    assert_dual_parity!(&source, "TIMED_OUT CORE.Task 2\n123\n");
}

#[test]
fn core_async_unawaited_and_released_tasks_clean_up_without_leaks() {
    let source = r#"ASYNC FUNCTION Background(n AS INTEGER) AS INTEGER OR Error
    RETURN n + 1
END FUNCTION

FUNCTION SpawnAndDrop() AS VOID OR Error
    LET t1 AS Task OR Error = ASYNC(Background, 1)
    IF t1 IS Error THEN
        RETURN t1
    END IF
    RELEASE t1
    LET t2 AS Task OR Error = ASYNC(Background, 2)
    IF t2 IS Error THEN
        RETURN t2
    END IF
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET r AS VOID OR Error = SpawnAndDrop()
    IF r IS Error THEN
        PRINT "ERR"
    ELSE
        PRINT "CLEAN"
    END IF
END FUNCTION
"#;
    assert_dual_parity!(source, "CLEAN\n");
}
