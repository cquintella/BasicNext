// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Steps and runtime errors of one thread of a debugged program
//! (ide-tooling.md, "Threads").

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::{Value, json};

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;
#[path = "support/dap_threads.rs"]
#[allow(dead_code, reason = "each test file uses part of the helpers")]
mod dap_threads;

use dap_client::{Client, line_of};
use dap_threads::{
    launched, launched_with, leave, name_of, stack, stopped_when, thread_of, waits_at,
};

/// A task a call further in than its loop, one that turns until `Start` ends,
/// and a `Start` that waits a little, again and again.
const CALLS: &str = "ASYNC FUNCTION Turning() AS INTEGER OR Error
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
    RETURN turns
END FUNCTION
FUNCTION Twice(n AS INTEGER) AS INTEGER
    LET d AS INTEGER = n * 2
    RETURN d
END FUNCTION
ASYNC FUNCTION Worker(n AS INTEGER) AS INTEGER OR Error
    LET a AS INTEGER = Twice(n)
    LET b AS INTEGER = Twice(a)
    LET c AS INTEGER = b + 1
    RETURN c
END FUNCTION
FUNCTION Start() AS VOID
    LET other AS Task OR Error = ASYNC(Turning)
    LET work AS Task OR Error = ASYNC(Worker, 5)
    LET waits AS INTEGER = 0
    WHILE other IS Task
        LET ended AS INTEGER OR Error = AWAIT(other, 50)
        waits = waits + 1
    END WHILE
END FUNCTION
";
const FIRST_CALL: u64 = 13;
const SECOND_CALL: u64 = 14;
const LAST_SUM: u64 = 15;
const AWAIT: u64 = 23;

/// Where a step of `thread` ends: the function and the line.
fn stepped(client: &mut Client, thread: u64, command: &str) -> (String, u64) {
    client.request(command, &json!({"threadId": thread}));
    let stop = client.event("stopped");
    assert_eq!(stop["body"]["reason"], "step", "{command}: {stop}");
    assert_eq!(stop["body"]["threadId"], thread, "{command}: {stop}");
    let top = stack(client, thread)[0].clone();
    (name_of(&top).to_owned(), line_of(&top))
}

/// The thread the program stops in, for `reason`.
fn stopped_for(client: &mut Client, reason: &str) -> u64 {
    let stop = client.event("stopped");
    assert_eq!(stop["body"]["reason"], reason, "{stop}");
    stop["body"]["threadId"].as_u64().expect("a thread")
}

#[test]
fn steps_end_in_the_thread_that_asked_while_the_others_run() {
    let (mut client, _directory) = launched(CALLS, &json!([{"line": FIRST_CALL}]));
    let worker = stopped_for(&mut client, "breakpoint");
    let mut step = |command: &str| stepped(&mut client, worker, command);
    assert_eq!(step("stepIn"), ("Twice".to_owned(), 9));
    assert_eq!(step("next"), ("Twice".to_owned(), 10));
    assert_eq!(step("stepOut").0, "Worker");
    let mut at = step("next");
    if at.1 == FIRST_CALL {
        at = step("next");
    }
    assert_eq!(at, ("Worker".to_owned(), SECOND_CALL));
    assert_eq!(
        step("next"),
        ("Worker".to_owned(), LAST_SUM),
        "over the call"
    );
    leave(&mut client);
}

/// The thread that steps is not the one the program stopped in.
#[test]
fn a_thread_the_program_did_not_stop_in_steps_from_where_it_is_shown() {
    let (mut client, _directory) = launched(CALLS, &json!([{"line": FIRST_CALL}]));
    let worker = stopped_for(&mut client, "breakpoint");
    let turning = stopped_when_again(&mut client, worker);
    let mut line = line_of(&stack(&mut client, turning)[0]);
    for _ in 0..6 {
        let next = if line == 3 { 4 } else { 3 };
        let ended = stepped(&mut client, turning, "next");
        assert_eq!(ended, ("Turning".to_owned(), next), "from line {line}");
        line = next;
    }
    leave(&mut client);
}

/// Steps `worker` until `Turning` is in its loop, held there by the stop.
fn stopped_when_again(client: &mut Client, worker: u64) -> u64 {
    client.request("continue", &json!({"threadId": worker}));
    stopped_when(
        client,
        "Turning in its loop, not the stopped thread",
        |client| {
            let turning = thread_of(client, "Turning")?;
            let line = line_of(stack(client, turning).first()?);
            let stopped = client.request("stackTrace", &json!({}));
            let first = name_of(&stopped["body"]["stackFrames"][0]).to_owned();
            ((3..=4).contains(&line) && first != "Turning").then_some(turning)
        },
    )
}

#[test]
fn a_step_of_a_thread_that_waits_ends_after_the_wait() {
    let (mut client, _directory) = launched(CALLS, &json!([]));
    stopped_when(&mut client, "Start in its AWAIT", |client| {
        waits_at(client, 1, AWAIT).then_some(())
    });
    let ended = stepped(&mut client, 1, "next");
    assert_eq!(ended, ("Start".to_owned(), AWAIT + 1));
    leave(&mut client);
}

#[test]
fn a_breakpoint_of_another_thread_ends_the_step() {
    let points = json!([{"line": 2}, {"line": 14}]);
    let (mut client, _directory) = launched(FAILS, &points);
    assert_eq!(
        stopped_for(&mut client, "breakpoint"),
        1,
        "Start at its call"
    );
    client.request("next", &json!({"threadId": 1}));
    let task = stopped_for(&mut client, "breakpoint");
    assert_ne!(task, 1, "the task the call waits for");
    client.request("continue", &json!({"threadId": task}));
    let (printed, _) = ending(&mut client);
    assert_eq!(printed, "TRUE\nafter\n", "the step does not come back");
}

#[test]
fn a_step_of_a_thread_that_is_not_live_is_refused() {
    let (mut client, _directory) = launched(CALLS, &json!([{"line": FIRST_CALL}]));
    stopped_for(&mut client, "breakpoint");
    for command in ["next", "stepIn", "stepOut"] {
        let reason = client.refused(command, &json!({"threadId": 99}));
        assert!(reason.contains("99"), "{command}: {reason}");
    }
    leave(&mut client);
}

/// A task that divides by the 0 it is given, and a `Start` that goes on.
const FAILS: &str = "ASYNC FUNCTION Divide(by AS INTEGER) AS INTEGER OR Error
    LET top AS INTEGER = 7
    LET quotient AS INTEGER = top DIV by
    RETURN quotient
END FUNCTION
FUNCTION Waits() AS VOID
    LET task AS Task OR Error = ASYNC(Divide, 0)
    IF task IS Task THEN
        LET result AS INTEGER OR Error = AWAIT(task, 60000)
        PRINT result IS Error
    END IF
END FUNCTION
FUNCTION Start() AS VOID
    Waits()
    PRINT \"after\"
END FUNCTION
";

/// What the program prints and how it exits.
fn ending(client: &mut Client) -> (String, Value) {
    let mut printed = String::new();
    loop {
        let kept = client.events.pop_front();
        let event = kept.unwrap_or_else(|| client.next_message());
        assert_ne!(event["event"], "stopped", "{event}");
        if event["event"] == "output" && event["body"]["category"] == "stdout" {
            printed.push_str(event["body"]["output"].as_str().expect("a text"));
        } else if event["event"] == "exited" {
            return (printed, event["body"]["exitCode"].clone());
        }
    }
}

#[test]
fn a_runtime_error_stops_in_its_task_and_ends_only_it() {
    for filters in [json!([]), json!(["runtimeError"])] {
        let (mut client, _directory) = launched_with(FAILS, &json!([]), &filters);
        if filters != json!([]) {
            let task = stopped_for(&mut client, "exception");
            assert_ne!(task, 1, "the task, not Start");
            let info = client.request("exceptionInfo", &json!({"threadId": task}));
            assert_eq!(info["body"]["exceptionId"], "DIVISION_BY_ZERO", "{info}");
            let top = stack(&mut client, task)[0].clone();
            assert_eq!((name_of(&top), line_of(&top)), ("Divide", 3));
            let shown = client.request("evaluate", &json!({"expression": "top"}));
            assert_eq!(shown["body"]["result"], "7 AS INT32", "{shown}");
            client.request("continue", &json!({"threadId": task}));
        }
        let (printed, code) = ending(&mut client);
        assert_eq!(printed, "TRUE\nafter\n", "filters {filters}");
        assert_eq!(code, 0, "filters {filters}");
    }
}

/// A task that calls itself without end, with an expression evaluated at each
/// call: the last ones have little stack left.
const ENDLESS: &str = "ASYNC FUNCTION Worker(own AS INTEGER) AS INTEGER OR Error
    RETURN Down(own)
END FUNCTION
FUNCTION Down(n AS INTEGER) AS INTEGER
    LET next AS INTEGER = n + 1
    RETURN Down(next)
END FUNCTION
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Worker, 0)
    IF task IS Task THEN
        LET ended AS INTEGER OR Error = AWAIT(task, 60000)
        PRINT ended IS Error
    END IF
END FUNCTION
";

#[test]
fn a_deep_condition_in_a_deep_task_does_not_end_the_adapter() {
    const LEVELS: usize = 200;
    let condition = format!("{}n < 0{}", "(TRUE AND ".repeat(LEVELS), ")".repeat(LEVELS));
    let points = json!([{"line": 6, "condition": condition}]);
    let (mut client, _directory) = launched(ENDLESS, &points);
    let mut printed = String::new();
    loop {
        let kept = client.events.pop_front();
        let event = kept.unwrap_or_else(|| client.next_message());
        let body = &event["body"];
        match event["event"].as_str() {
            Some("stopped") => {
                let why = body["text"].as_str().unwrap_or_default();
                assert!(why.contains("stack"), "the condition was refused: {event}");
                client.request("continue", &json!({"threadId": body["threadId"]}));
            }
            Some("output") if body["category"] == "stdout" => {
                printed.push_str(body["output"].as_str().expect("a text"));
            }
            Some("terminated") => break,
            _ => {}
        }
    }
    assert_eq!(printed, "TRUE\n", "only the task fails");
}
