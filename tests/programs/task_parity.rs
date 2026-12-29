// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Core tasks behave the same in `bni` and in a native program after a
//! failure: a failed task replays one error on every `AWAIT`, and tasks that
//! stop leave every worker able to run the next task. `dual_parity` also
//! checks that no handle is left live at exit.

use super::support::{TestDir, bnc, dual_parity, run};
use std::{fs, process::Command, time::Duration};

fn all_modes(source: &str, expected: &str) {
    dual_parity(source, Some(expected));
    let dir = TestDir::new("dynamic-task-parity").expect("test directory");
    let path = dir.join("main.bn");
    let binary = dir.join(format!("task{}", std::env::consts::EXE_SUFFIX));
    fs::write(&path, source).expect("write task program");
    let timeout = Duration::from_secs(30);
    let built = run(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&path)
            .arg("-o")
            .arg(&binary),
        None,
        timeout,
    )
    .expect("compile dynamic task program");
    assert!(
        built.status.success(),
        "dynamic bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = run(&mut Command::new(binary), None, timeout).expect("run dynamic task program");
    assert!(
        output.status.success(),
        "dynamic task program: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, expected.as_bytes(), "dynamic stdout");
    assert!(
        output.stderr.is_empty(),
        "dynamic stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn task_parity_1_a_failed_task_gives_one_error_on_every_await() {
    let source = r#"
ASYNC FUNCTION Fail() AS INTEGER OR Error
    LET nul AS STRING OR Error = CHAR(0)
    IF nul IS Error THEN
        RETURN nul
    END IF
    RETURN NEW Error("Example.Worker", 9, "Example.Worker.Fail", "worker" + nul + "failed", "worker detail")
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET t AS Task OR Error = ASYNC(Fail)
    IF t IS Error THEN
        RETURN t
    END IF
    FOR i AS INTEGER = 1 TO 3
        LET r AS INTEGER OR Error = AWAIT(t, 5000)
        IF r IS Error THEN
            PRINT r.Domain, r.Code, r.Message, r.Cause
        ELSE
            PRINT "value", r
        END IF
    END FOR
    RELEASE t
END FUNCTION
"#;
    all_modes(
        source,
        "CORE.Task 6 task failed worker error 9: worker\\0failed\n"
            .repeat(3)
            .as_str(),
    );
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
        LET t AS Task OR Error = ASYNC(Halt, i)
        IF t IS Error THEN
            RETURN t
        END IF
        LET r AS INTEGER OR Error = AWAIT(t, 5000)
        IF r IS Error THEN
            IF r.Code = 9 AND LEN(r.Cause) > 0 THEN
                stopped = stopped + 1
            END IF
        END IF
        RELEASE t
    END FOR
    PRINT "stopped", stopped
    LET last AS Task OR Error = ASYNC(Twice, 21)
    IF last IS Error THEN
        RETURN last
    END IF
    LET value AS INTEGER OR Error = AWAIT(last, 5000)
    IF value IS Error THEN
        PRINT "error", value.Code
    ELSE
        PRINT "value", value
    END IF
    RELEASE last
END FUNCTION
"#;
    all_modes(source, "stopped 24\nvalue 42\n");
}

#[test]
fn await_can_be_passed_directly_to_a_typed_parameter() {
    let source = r#"
ASYNC FUNCTION Worker(fail AS BOOLEAN) AS STRING OR Error
    IF fail THEN
        RETURN NEW Error("Example.Worker", 42, "Worker", "worker failed", "worker detail")
    END IF
    RETURN "task value"
END FUNCTION

FUNCTION Show(value AS STRING OR Error) AS VOID
    IF value IS Error THEN
        PRINT value.Domain, value.Code, value.Cause
    ELSE
        PRINT value
    END IF
END FUNCTION

FUNCTION WrongType(value AS INTEGER OR Error) AS VOID
    IF value IS Error THEN
        PRINT value.Domain, value.Code, value.Operation, LEN(value.Cause) > 0
    ELSE
        PRINT value
    END IF
END FUNCTION

FUNCTION Start() AS VOID OR Error
    FOR EACH fail IN [FALSE, TRUE]
        LET t AS Task OR Error = ASYNC(Worker, fail)
        IF t IS Error THEN
            RETURN t
        END IF
        Show(AWAIT(t, 2000))
        LET value AS STRING OR Error = AWAIT(t, 2000)
        Show(value)
        IF NOT fail THEN
            WrongType(AWAIT(t, 2000))
            AWAIT(t, 2000)
            Show(AWAIT(t, 2000))
        END IF
        RELEASE t
    END FOR
END FUNCTION
"#;
    all_modes(
        source,
        "task value\ntask value\nCORE.Task 1 AWAIT TRUE\ntask value\nCORE.Task 6 worker error 42: worker failed\nCORE.Task 6 worker error 42: worker failed\n",
    );
}

#[test]
fn multi_argument_tasks_keep_every_declared_parameter_and_string_lifetime() {
    let source = r#"
ASYNC FUNCTION Summarize(x AS FLOAT32, tag AS INTEGER, label AS STRING, flag AS BOOLEAN, small AS INT16) AS STRING OR Error
    IF flag THEN
        RETURN label + ":" + STR(tag) + ":" + STR(small) + ":" + STR((x * 2.0) AS FLOAT)
    END IF
    RETURN "off"
END FUNCTION

ASYNC FUNCTION Scale(x AS FLOAT32, unused AS INT16) AS FLOAT OR Error
    RETURN (x * 2.0) AS FLOAT
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET a AS FLOAT32 = 1.5
    LET dynamicLabel AS STRING = "item" + "-four"
    LET first AS Task OR Error = ASYNC(Summarize, a, 4, dynamicLabel, TRUE, -7)
    dynamicLabel = ""
    IF first IS Error THEN
        RETURN first
    END IF
    LET second AS Task OR Error = ASYNC(Scale, a, 4)
    IF second IS Error THEN
        RELEASE first
        RETURN second
    END IF
    LET summary AS STRING OR Error = AWAIT(first, 5000)
    RELEASE first
    IF summary IS Error THEN
        RELEASE second
        RETURN summary
    END IF
    LET scaled AS FLOAT OR Error = AWAIT(second, 5000)
    RELEASE second
    IF scaled IS Error THEN
        RETURN scaled
    END IF
    PRINT summary
    PRINT scaled
END FUNCTION
"#;
    all_modes(source, "item-four:4:-7:3.0\n3.0\n");
}

#[test]
fn await_as_a_type_is_that_type_or_error_in_any_expression() {
    let source = r#"
ASYNC FUNCTION Number() AS INTEGER OR Error
    RETURN 7
END FUNCTION

ASYNC FUNCTION Word(fail AS BOOLEAN) AS STRING OR Error
    IF fail THEN
        RETURN NEW Error("Example.Word", 3, "Word", "no word", "asked to fail")
    END IF
    RETURN "se" + "ven"
END FUNCTION

ASYNC FUNCTION Ratio() AS FLOAT OR Error
    RETURN 2.5
END FUNCTION

ASYNC FUNCTION Answer() AS BOOLEAN OR Error
    RETURN TRUE
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET number AS Task OR Error = ASYNC(Number)
    LET word AS Task OR Error = ASYNC(Word, FALSE)
    LET failed AS Task OR Error = ASYNC(Word, TRUE)
    LET ratio AS Task OR Error = ASYNC(Ratio)
    LET answer AS Task OR Error = ASYNC(Answer)
    IF number IS Error OR word IS Error OR failed IS Error OR ratio IS Error OR answer IS Error THEN
        STOP 1
    END IF
    PRINT AWAIT(number, 5000) AS INTEGER, AWAIT(word, 5000) AS STRING
    PRINT AWAIT(ratio, 5000) AS FLOAT, AWAIT(answer, 5000) AS BOOLEAN
    PRINT number.Wait(5000) AS INTEGER, (AWAIT(word, 5000)) AS STRING
    PRINT AWAIT(failed, 5000) AS STRING IS Error, AWAIT(number, 5000) AS STRING IS Error
    PRINT TYPEOF(AWAIT(number, 5000) AS INTEGER)
    LET kept AS STRING OR Error = AWAIT(word, 5000) AS STRING
    PRINT kept
    AWAIT(number, 5000)
END FUNCTION
"#;
    all_modes(
        source,
        "7 seven\n2.5 TRUE\n7 seven\nTRUE TRUE\nINT32 OR Error\nseven\n",
    );
}

/// A worker that is a plain `FUNCTION` gives each result type without
/// `OR Error`; the extremes keep their sign.
#[test]
fn a_plain_worker_gives_each_result_type() {
    all_modes(
        r#"
FUNCTION Whole(n AS INTEGER) AS INTEGER
    RETURN n
END FUNCTION

FUNCTION Real() AS FLOAT
    RETURN -1.5
END FUNCTION

FUNCTION Text(n AS INTEGER) AS STRING
    RETURN "text " + (n AS STRING)
END FUNCTION

FUNCTION Truth(value AS BOOLEAN) AS BOOLEAN
    RETURN value
END FUNCTION

FUNCTION Start() AS VOID
    LET whole AS Task OR Error = ASYNC(Whole, -2147483648)
    LET real AS Task OR Error = ASYNC(Real)
    LET text AS Task OR Error = ASYNC(Text, 7)
    LET yes AS Task OR Error = ASYNC(Truth, TRUE)
    LET no AS Task OR Error = ASYNC(Truth, FALSE)
    IF whole IS Error OR real IS Error OR text IS Error OR yes IS Error OR no IS Error THEN
        STOP 1
    END IF
    PRINT AWAIT(whole, 5000) AS INTEGER, AWAIT(real, 5000) AS FLOAT
    PRINT AWAIT(text, 5000) AS STRING, AWAIT(text, 5000) AS STRING
    PRINT AWAIT(yes, 5000) AS BOOLEAN, AWAIT(no, 5000) AS BOOLEAN
    PRINT AWAIT(whole, 5000) AS STRING IS Error
END FUNCTION
"#,
        "-2147483648 -1.5\ntext 7 text 7\nTRUE FALSE\nTRUE\n",
    );
}

/// `FALSE` crosses the task boundary as `FALSE`, as an argument and as a result.
#[test]
fn a_false_result_of_a_task_stays_false() {
    all_modes(
        "
ASYNC FUNCTION Same(value AS BOOLEAN) AS BOOLEAN OR Error
    PRINT value
    RETURN value
END FUNCTION

FUNCTION Start() AS VOID
    FOR n AS INTEGER = 1 TO 4
        LET task AS Task OR Error = ASYNC(Same, n % 2 = 0)
        IF task IS Error THEN
            STOP 1
        END IF
        LET given AS BOOLEAN OR Error = AWAIT(task, 5000)
        PRINT given
    END FOR
END FUNCTION
",
        &"FALSE\nFALSE\nTRUE\nTRUE\n".repeat(2),
    );
}
