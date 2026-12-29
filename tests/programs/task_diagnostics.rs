// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A run-time diagnostic in a task (0.7.md, "Isolation and conformance"): it
//! ends the task alone, runs no `DESTRUCTOR`, goes to the task's standard
//! error, and is the `Cause` of the `TASK_FAILED` its `AWAIT` returns.

use super::parity_regressions::run_inline_arc_parity;

/// `Loud` prints when destroyed: what a task that ends by a diagnostic never
/// does. `Report` prints what an `AWAIT` returned.
const COMMON: &str = r#"
CLASS Loud
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Touch() AS VOID
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "destructor ran"
    END FUNCTION
END CLASS

FUNCTION Report(result AS INTEGER OR Error) AS VOID
    IF result IS Error THEN
        PRINT result.Domain, result.Code, result.Operation, result.Message
        PRINT result.Cause
    ELSE
        PRINT "value", result
    END IF
END FUNCTION
"#;

/// In the three modes, a task that runs `body` ends with a diagnostic whose
/// first line is `error[code]: ` and `text`, and the program goes on.
fn contained(declarations: &str, body: &str, code: &str, text: &str) {
    let source = format!(
        r#"{COMMON}
{declarations}
ASYNC FUNCTION Work(zero AS INTEGER) AS INTEGER OR Error
    LET loud AS Loud = NEW Loud()
    loud.Touch()
    PRINT "in the task"
{body}
    PRINT "never"
    RETURN zero
END FUNCTION

FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Work, LEN(""))
    IF task IS Error THEN
        STOP 3
    END IF
    Report(AWAIT(task, 10000))
    EPRINT "after the AWAIT"
    PRINT "the program goes on"
END FUNCTION
"#
    );
    for (mode, output) in run_inline_arc_parity("task-diagnostic", &source) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            stdout,
            format!(
                "in the task\nCORE.Task 6 AWAIT task failed\n{code}: {text}\nthe program goes on\n"
            ),
            "{mode}: {body}\n{stderr}"
        );
        let first = format!("error[{code}]: {text}\n");
        assert!(stderr.contains(&first), "{mode}: {body}\n{stderr}");
        assert!(stderr.contains("main.bn:"), "{mode}: {body}\n{stderr}");
        assert!(
            stderr.ends_with("after the AWAIT\n"),
            "{mode}: {body}\n{stderr}"
        );
        assert_eq!(output.status.code(), Some(0), "{mode}: {body}");
    }
}

const DIVISION: &str = "Division by zero: % cannot use zero as its divisor.";

#[test]
fn an_arithmetic_failure() {
    contained("", "    PRINT 7 % zero", "DIVISION_BY_ZERO", DIVISION);
}

#[test]
fn an_index_outside_a_vector_or_a_string() {
    contained(
        "",
        "    LET v AS INTEGER[2] = [1, 2]\n    PRINT v[zero + 5]",
        "INDEX_OUT_OF_BOUNDS",
        "Index out of bounds: Index 5 is outside vector (bound: 2).",
    );
    contained(
        "",
        "    LET s AS STRING = \"abc\"\n    PRINT s + s[zero + 5]",
        "INDEX_OUT_OF_BOUNDS",
        "Index out of bounds: Index 5 is outside string (bound: 3).",
    );
}

#[test]
fn a_date_that_does_not_exist() {
    contained(
        "",
        "    LET d AS DATE = Date.Parse(\"2026-13-45\")\n    PRINT d",
        "INVALID_DATE",
        "Invalid date: 2026-13-45 is not a valid DATE",
    );
}

#[test]
fn a_recursion_with_no_end() {
    contained(
        "FUNCTION Deep(n AS INTEGER) AS INTEGER\n    RETURN Deep(n + 1) + 1\nEND FUNCTION",
        "    PRINT Deep(zero)",
        "STACK_OVERFLOW",
        "Stack overflow: Calling Deep would exhaust the call stack.",
    );
}

/// The text the calling function was building is released with its frame.
#[test]
fn a_function_the_task_calls() {
    contained(
        r"FUNCTION Inner(zero AS INTEGER, text AS STRING) AS STRING
    LET loud AS Loud = NEW Loud()
    loud.Touch()
    RETURN text + STR(7 % zero)
END FUNCTION",
        "    PRINT \"a\" + STR(zero) + Inner(zero, \"b\" + STR(zero))",
        "DIVISION_BY_ZERO",
        DIVISION,
    );
}

/// Written, by a store, at the end of a block, and in the fields of another.
#[test]
fn a_destructor() {
    let bad = r"CLASS Bad
    PRIVATE zero AS INTEGER = LEN(STR(0)) - 1
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Touch() AS VOID
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT 7 % SELF.zero
    END FUNCTION
END CLASS
CLASS Holder
    PRIVATE loud AS Loud = NEW Loud()
    PRIVATE inner AS Bad = NEW Bad()
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS";
    for body in [
        "    LET b AS Bad = NEW Bad()\n    RELEASE b",
        "    LET b AS Bad OR NULL = NEW Bad()\n    b = NULL",
        "    IF zero = 0 THEN\n        LET b AS Bad = NEW Bad()\n        b.Touch()\n    END IF",
        "    LET h AS Holder OR NULL = NEW Holder()\n    h = NULL",
    ] {
        contained(bad, body, "DIVISION_BY_ZERO", DIVISION);
    }
}

#[test]
fn an_initializer() {
    contained(
        "CLASS Config\n    PUBLIC STATIC limit AS INTEGER = 7 % LEN(\"\")\nEND CLASS",
        "    PRINT Config.limit",
        "DIVISION_BY_ZERO",
        DIVISION,
    );
    contained(
        "STRUCT Point\n    PUBLIC x AS INTEGER = 7 % LEN(\"\")\nEND STRUCT",
        "    LET p AS Point\n    PRINT p.x",
        "DIVISION_BY_ZERO",
        DIVISION,
    );
}

/// The inner task's diagnostic reaches the program through the outer one.
#[test]
fn a_task_inside_a_task() {
    let source = format!(
        r#"{COMMON}
ASYNC FUNCTION Inner(zero AS INTEGER) AS INTEGER OR Error
    RETURN 7 % zero
END FUNCTION

ASYNC FUNCTION Outer(zero AS INTEGER) AS INTEGER OR Error
    LET task AS Task OR Error = ASYNC(Inner, zero)
    IF task IS Error THEN
        RETURN 1
    END IF
    Report(AWAIT(task, 10000))
    PRINT "the outer task goes on"
    RETURN 42
END FUNCTION

FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Outer, LEN(""))
    IF task IS Error THEN
        STOP 3
    END IF
    Report(AWAIT(task, 10000))
END FUNCTION
"#
    );
    for (mode, output) in run_inline_arc_parity("task-in-task-diagnostic", &source) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!(
                "CORE.Task 6 AWAIT task failed\nDIVISION_BY_ZERO: {DIVISION}\n\
                 the outer task goes on\nvalue 42\n"
            ),
            "{mode}: {stderr}"
        );
        assert_eq!(
            stderr.matches("error[DIVISION_BY_ZERO]").count(),
            1,
            "{mode}"
        );
        assert_eq!(output.status.code(), Some(0), "{mode}");
    }
}

/// `Start` is no task: its diagnostic ends the program with status 1, also
/// after a task ended by one.
#[test]
fn the_program_itself_still_ends() {
    let source = format!(
        r#"{COMMON}
ASYNC FUNCTION Work(zero AS INTEGER) AS INTEGER OR Error
    RETURN 7 % zero
END FUNCTION

FUNCTION Start() AS VOID
    LET zero AS INTEGER = LEN("")
    LET task AS Task OR Error = ASYNC(Work, zero)
    IF task IS Error THEN
        STOP 3
    END IF
    Report(AWAIT(task, 10000))
    PRINT 9 % zero
    PRINT "never"
END FUNCTION
"#
    );
    for (mode, output) in run_inline_arc_parity("start-diagnostic", &source) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("CORE.Task 6 AWAIT task failed\nDIVISION_BY_ZERO: {DIVISION}\n"),
            "{mode}: {stderr}"
        );
        assert_eq!(
            stderr.matches("error[DIVISION_BY_ZERO]").count(),
            2,
            "{mode}"
        );
        assert_eq!(output.status.code(), Some(1), "{mode}");
    }
}
