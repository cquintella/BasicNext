// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Core tasks behave the same in `bni` and in a native program after a
//! failure: a failed task replays one error on every `AWAIT`, and tasks that
//! stop leave every worker able to run the next task. `dual_parity` also
//! checks that no handle is left live at exit.

use super::support::dual_parity;

#[test]
fn task_parity_1_a_failed_task_gives_one_error_on_every_await() {
    let source = r#"
IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Fail() AS INTEGER OR Error
    LET f AS FS.File OR Error = FS.Open("/nonexistent-task-parity-file", 0)
    IF f IS Error THEN
        RETURN f
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t AS Task OR Error = ASYNC Fail()
    IF t IS Error THEN
        RETURN t
    END IF
    FOR i AS INTEGER = 1 TO 3
        LET r AS INTEGER OR Error = AWAIT t(5000)
        IF r IS Error THEN
            PRINT "error", r.Code
        ELSE
            PRINT "value", r
        END IF
    END FOR
    RELEASE t
END FUNCTION
"#;
    dual_parity(source, Some("error 2\nerror 2\nerror 2\n"));
}

/// More stopping tasks than core workers (8): none is lost, so the task
/// submitted after them still completes.
#[test]
fn task_parity_1_stopping_tasks_lose_no_worker() {
    let source = r#"
ASYNC FUNCTION Halt(code AS INTEGER) AS INTEGER OR Error
    STOP code
END FUNCTION

ASYNC FUNCTION Twice(n AS INTEGER) AS INTEGER OR Error
    RETURN n * 2
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET stopped AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 24
        LET t AS Task OR Error = ASYNC Halt(i)
        IF t IS Error THEN
            RETURN t
        END IF
        LET r AS INTEGER OR Error = AWAIT t(5000)
        IF r IS Error THEN
            stopped = stopped + 1
        END IF
        RELEASE t
    END FOR
    PRINT "stopped", stopped
    LET last AS Task OR Error = ASYNC Twice(21)
    IF last IS Error THEN
        RETURN last
    END IF
    LET value AS INTEGER OR Error = AWAIT last(5000)
    IF value IS Error THEN
        PRINT "error", value.Code
    ELSE
        PRINT "value", value
    END IF
    RELEASE last
END FUNCTION
"#;
    dual_parity(source, Some("stopped 24\nvalue 42\n"));
}
