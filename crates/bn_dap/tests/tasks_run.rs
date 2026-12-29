// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `ASYNC` tasks as threads of the debugger (ide-tooling.md, "Threads").

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::{Value, json};
use std::time::Instant;

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, MESSAGE_WAIT, TestDirectory, line_of};

/// Two tasks of one function, one after the other.
const TWO_TASKS: &str = "ASYNC FUNCTION Worker(n AS INTEGER) AS INTEGER OR Error
    LET d AS INTEGER = n * 2
    RETURN d
END FUNCTION
FUNCTION Run(n AS INTEGER) AS VOID
    LET task AS Task OR Error = ASYNC(Worker, n)
    IF task IS Task THEN
        LET d AS INTEGER OR Error = AWAIT(task, 60000)
        PRINT d
    END IF
END FUNCTION
FUNCTION Start() AS VOID
    Run(3)
    Run(4)
END FUNCTION
";
/// The `RETURN` of `Worker`.
const RETURN: u64 = 3;

/// A task that never ends by itself, and a `Start` that waits for it.
const ENDLESS: &str = "ASYNC FUNCTION Worker() AS INTEGER OR Error
    LET n AS INTEGER = 0
    WHILE TRUE
        n = 1 - n
    END WHILE
    RETURN n
END FUNCTION
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Worker)
    IF task IS Task THEN
        LET ended AS INTEGER OR Error = AWAIT(task, 60000)
    END IF
END FUNCTION
";

fn launched(source: &str, points: &Value) -> (Client, TestDirectory) {
    let directory = TestDirectory::new("dap-tasks");
    let program = directory.write("tasks.bn", source);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": points}),
    );
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    (client, directory)
}

/// The names of the threads, by number.
fn threads(client: &mut Client) -> Vec<(u64, String)> {
    let answer = client.request("threads", &json!({}));
    let threads = answer["body"]["threads"].as_array().expect("threads");
    threads
        .iter()
        .map(|thread| {
            let name = thread["name"].as_str().expect("a name").to_owned();
            (thread["id"].as_u64().expect("a number"), name)
        })
        .collect()
}

/// The top frame of `thread` and the value of `n` there.
fn standing(client: &mut Client, thread: u64) -> (String, u64, String) {
    let stack = client.request("stackTrace", &json!({"threadId": thread}));
    let frame = stack["body"]["stackFrames"][0].clone();
    let value = client.request("evaluate", &json!({"expression": "n"}));
    let text = |value: &Value| value.as_str().expect("a text").to_owned();
    (
        text(&frame["name"]),
        line_of(&frame),
        text(&value["body"]["result"]),
    )
}

/// The next event, one that came before an answer first.
fn next(client: &mut Client) -> Value {
    let kept = client.events.pop_front();
    kept.unwrap_or_else(|| client.next_message())
}

/// Everything the adapter sends until the program ends.
fn rest(client: &mut Client) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let event = next(client);
        let ended = event["event"] == "terminated";
        events.push(event);
        if ended {
            return events;
        }
    }
}

fn printed(events: &[Value]) -> String {
    events
        .iter()
        .filter(|event| event["event"] == "output" && event["body"]["category"] == "stdout")
        .filter_map(|event| event["body"]["output"].as_str())
        .collect()
}

#[test]
fn a_breakpoint_stops_in_each_task() {
    let (mut client, _directory) = launched(TWO_TASKS, &json!([{"line": RETURN}]));
    let start = (1, "Start".to_owned());
    for (thread, argument) in [(2, "3 AS INT32"), (3, "4 AS INT32")] {
        let stop = client.event("stopped");
        assert_eq!(stop["body"]["reason"], "breakpoint", "{stop}");
        assert_eq!(stop["body"]["threadId"], thread, "{stop}");
        assert_eq!(stop["body"]["allThreadsStopped"], true, "{stop}");
        let worker = (thread, format!("Worker #{thread}"));
        assert_eq!(threads(&mut client), [start.clone(), worker]);
        assert_eq!(
            standing(&mut client, thread),
            ("Worker".to_owned(), RETURN, argument.to_owned())
        );
        client.request("continue", &json!({"threadId": thread}));
    }
    let events = rest(&mut client);
    assert_eq!(printed(&events), "8\n", "after the second stop");
    assert_eq!(threads(&mut client), [start], "every task ended");
}

#[test]
fn thread_events_tell_the_start_and_the_end_of_a_task() {
    let (mut client, _directory) = launched(TWO_TASKS, &json!([]));
    let told = rest(&mut client)
        .iter()
        .filter(|event| event["event"] == "thread")
        .map(|event| event["body"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        told,
        [
            json!({"reason": "started", "threadId": 2}),
            json!({"reason": "exited", "threadId": 2}),
            json!({"reason": "started", "threadId": 3}),
            json!({"reason": "exited", "threadId": 3}),
        ]
    );
}

#[test]
fn a_count_of_hits_adds_those_of_every_thread() {
    let point = json!([{"line": RETURN, "hitCondition": "2"}]);
    let (mut client, _directory) = launched(TWO_TASKS, &point);
    let stop = client.event("stopped");
    assert_eq!(stop["body"]["threadId"], 3, "the second hit: {stop}");
    client.request("continue", &json!({"threadId": 3}));
    let events = rest(&mut client);
    assert!(events.iter().all(|event| event["event"] != "stopped"));
}

#[test]
fn a_pause_stops_the_program_in_a_task_and_the_end_ends_it() {
    let (mut client, _directory) = launched(ENDLESS, &json!([]));
    client.event("thread");
    // `Start` may not have reached its `AWAIT` when the task begins.
    let started = Instant::now();
    loop {
        client.request("pause", &json!({"threadId": 2}));
        let stop = client.event("stopped");
        assert_eq!(stop["body"]["reason"], "pause", "{stop}");
        if stop["body"]["threadId"] == 2 {
            break;
        }
        assert!(
            started.elapsed() < MESSAGE_WAIT,
            "Start never waits: {stop}"
        );
        client.request("continue", &json!({"threadId": 1}));
    }
    client.request("continue", &json!({"threadId": 2}));
    client.assert_ends_within(|client| {
        client.request("disconnect", &json!({}));
    });
}

#[test]
fn the_end_of_start_ends_a_task_nobody_awaits() {
    let source = ENDLESS.replace(
        "        LET ended AS INTEGER OR Error = AWAIT(task, 60000)\n",
        "        PRINT \"end\"\n",
    );
    let (mut client, _directory) = launched(&source, &json!([{"line": 11}]));
    // The task begins before `Start` ends: a stopped program begins its tasks.
    let (mut stopped, mut begun) = (false, false);
    while !(stopped && begun) {
        let event = next(&mut client);
        stopped |= event["event"] == "stopped";
        begun |= event["event"] == "thread";
    }
    client.request("continue", &json!({"threadId": 1}));
    let events = rest(&mut client);
    assert_eq!(printed(&events), "end\n");
    let end = json!({"reason": "exited", "threadId": 2});
    assert!(
        events.iter().any(|event| event["body"] == end),
        "{events:?}"
    );
    client.assert_ends_within(|client| {
        client.request("disconnect", &json!({}));
    });
}
