// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! BN source that waits until the tasks submitted before it have finished,
//! without an `AWAIT` and without a clock.
//!
//! The runtime runs tasks in order on 8 threads (`CORE_TASK_WORKERS` of
//! `bn_rt`), and a thread takes a task only after the output of its last one
//! was handed over. So when 8 tasks that never end are all running, every task
//! submitted before them has finished. A file a task writes proves less: the
//! task still has to return.

/// The task that never ends; it goes with the functions of the program.
pub const HOLD_FUNCTION: &str = r"
ASYNC FUNCTION Hold(started AS STRING) AS INTEGER OR Error
    LET file AS FS.File OR Error = FS.Open(started, FS.WRITE)
    IF file IS Error THEN
        RETURN 0
    END IF
    WHILE TRUE
    END WHILE
    RETURN 1
END FUNCTION
";

/// Goes in `Start`, after the tasks to wait for. `{flag}` is the start of the
/// path of the files that say which holders run.
pub const WAIT_FOR_EARLIER_TASKS: &str = r#"
    FOR i AS INTEGER = 1 TO 8
        LET holder AS Task OR Error = ASYNC(Hold, "{flag}" + (i AS STRING))
        IF holder IS Error THEN
            RETURN
        END IF
    END FOR
    FOR i AS INTEGER = 1 TO 8
        LET started AS BOOLEAN = FALSE
        WHILE NOT started
            LET there AS BOOLEAN OR Error = FS.Exists("{flag}" + (i AS STRING))
            IF there IS BOOLEAN THEN
                started = there
            END IF
        END WHILE
    END FOR
"#;

/// `program` with `{hold}` and `{wait}` replaced by the two parts above, and
/// `{flag}` by `flag`.
pub fn program(program: &str, flag: &str) -> String {
    program
        .replace("{hold}", HOLD_FUNCTION)
        .replace("{wait}", WAIT_FOR_EARLIER_TASKS)
        .replace("{flag}", flag)
}
