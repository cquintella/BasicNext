// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! When a debugged program starts (ide-tooling.md): `initialized` follows an
//! accepted `launch`, and nothing runs before `configurationDone`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[allow(dead_code, reason = "each integration test uses part of the client")]
#[path = "support/dap_client.rs"]
mod dap_client;

use dap_client::{Client, TestDirectory, line_of};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// How long a program that must not run is given to run.
const QUIET: Duration = Duration::from_millis(300);
const RUNS: usize = 100;

const PROGRAM: &str =
    "FUNCTION Start() AS VOID\n    PRINT \"first\"\n    PRINT \"second\"\nEND FUNCTION\n";

/// The messages the adapter sends within [`QUIET`].
fn quiet_messages(client: &mut Client) -> Vec<Value> {
    let mut messages: Vec<Value> = client.events.drain(..).collect();
    while let Ok(message) = client.messages.recv_timeout(QUIET) {
        messages.push(message);
    }
    messages
}

/// Launches `program` and stops there: `initialized` came, the program waits.
fn launched(program: &Path) -> Client {
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.request("launch", &json!({"program": program}));
    client
}

fn set_breakpoint(client: &mut Client, program: &Path, line: u64) {
    let answer = client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": [{"line": line}]}),
    );
    assert_eq!(
        answer["body"]["breakpoints"][0]["verified"], true,
        "{answer}"
    );
}

#[test]
fn initialized_comes_once_after_an_accepted_launch() {
    let directory = TestDirectory::new("dap-start-initialized");
    let program = directory.write("main.bn", PROGRAM);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    assert_eq!(quiet_messages(&mut client), Vec::<Value>::new());
    client.refused("launch", &json!({"program": directory.join("absent.bn")}));
    assert_eq!(quiet_messages(&mut client), Vec::<Value>::new());

    client.request("launch", &json!({"program": program}));
    assert!(client.events.is_empty(), "the answer to launch comes first");
    let events = quiet_messages(&mut client);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["event"], "initialized");

    client.request("configurationDone", &json!({}));
    let mut names = Vec::new();
    while names.last().is_none_or(|name| name != "terminated") {
        let message = client.events.pop_front();
        let message = message.unwrap_or_else(|| client.next_message());
        names.push(message["event"].as_str().expect("an event").to_owned());
    }
    assert!(!names.contains(&"initialized".to_owned()), "{names:?}");
    assert!(names.contains(&"output".to_owned()), "{names:?}");
}

#[test]
fn a_breakpoint_between_launch_and_configuration_done_always_stops() {
    let directory = TestDirectory::new("dap-start-breakpoint");
    let program = directory.write("main.bn", PROGRAM);
    for run in 0..RUNS {
        let mut client = launched(&program);
        client.event("initialized");
        set_breakpoint(&mut client, &program, 2);
        client.request("configurationDone", &json!({}));
        let (reason, frames) = client.stopped();
        assert_eq!(
            (reason.as_str(), line_of(&frames[0])),
            ("breakpoint", 2),
            "run {run}"
        );
        client.assert_ends_within(|client| {
            client.request("disconnect", &json!({}));
        });
    }
}

#[test]
fn a_session_that_ends_before_configuration_done_runs_nothing() {
    let directory = TestDirectory::new("dap-start-disconnect");
    let program = directory.write("main.bn", PROGRAM);
    for command in ["disconnect", "terminate"] {
        let mut client = launched(&program);
        client.event("initialized");
        client.assert_ends_within(|client| {
            client.request(command, &json!({}));
        });
        let events: Vec<Value> = client
            .events
            .drain(..)
            .chain(client.messages.iter())
            .collect();
        let names: Vec<&str> = events
            .iter()
            .filter_map(|event| event["event"].as_str())
            .collect();
        assert_eq!(names, ["terminated"], "{command}");
    }
}

#[test]
fn a_client_that_goes_away_before_configuration_done_runs_nothing() {
    let directory = TestDirectory::new("dap-start-gone");
    let program = directory.write("main.bn", PROGRAM);
    let mut client = launched(&program);
    client.event("initialized");
    client.assert_ends_within(|client| client.requests = None);
    let ran = client
        .messages
        .iter()
        .any(|message| message["event"] == "output");
    assert!(!ran, "the program ran");
}

#[test]
fn a_request_out_of_order_is_refused_and_the_program_runs_once() {
    let directory = TestDirectory::new("dap-start-order");
    let program = directory.write("main.bn", PROGRAM);
    let other = directory.write(
        "other.bn",
        "FUNCTION Start() AS VOID\n    PRINT \"other\"\nEND FUNCTION\n",
    );
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.refused("configurationDone", &json!({}));
    client.request("launch", &json!({"program": program}));
    client.refused("launch", &json!({"program": other}));
    client.request("configurationDone", &json!({}));
    client.refused("configurationDone", &json!({}));
    client.refused("launch", &json!({"program": other}));

    let mut printed = String::new();
    loop {
        let message = client.events.pop_front();
        let message = message.unwrap_or_else(|| client.next_message());
        if message["event"] == "output" {
            printed.push_str(message["body"]["output"].as_str().expect("a text"));
        }
        if message["event"] == "terminated" {
            break;
        }
    }
    assert_eq!(printed, "first\nsecond\n");
}
