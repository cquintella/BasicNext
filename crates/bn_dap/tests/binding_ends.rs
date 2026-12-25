// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The end of a binding is no statement: the debugger stops at none of them
//! (ide-tooling.md, "Breakpoints").

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::json;

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, TestDirectory, line_of};

/// Blocks that declare what is released at their end: an alternative, an object
/// whose `DESTRUCTOR` runs, and an object of each turn of a loop.
const PROGRAM: &str = "CLASS Noted
    PUBLIC n AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)
        SELF.n = n
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"end\", SELF.n
    END FUNCTION
END CLASS
FUNCTION Give() AS INTEGER OR Error
    RETURN 1
END FUNCTION
FUNCTION Start() AS VOID
    IF TRUE THEN
        LET given AS INTEGER OR Error = Give()
        LET noted AS Noted = NEW Noted(7)
        PRINT given IS Error, noted.n
    END IF
    FOR i AS INTEGER = 1 TO 2
        LET turn AS Noted = NEW Noted(i)
        PRINT turn.n
    END FOR
    LET last AS Noted = NEW Noted(9)
    RELEASE last
    PRINT \"after\"
END FUNCTION
";
const DESTRUCTOR: u64 = 7;
const ALTERNATIVE: u64 = 15;
const OBJECT: u64 = 16;
const LAST_OF_BLOCK: u64 = 17;
const LOOP: u64 = 19;
const EACH_TURN: u64 = 20;
const RELEASE: u64 = 24;

/// Runs [`PROGRAM`] with a breakpoint at `line`; the client is at its first stop.
fn stopped_at(line: u64) -> (Client, TestDirectory) {
    let directory = TestDirectory::new("dap-binding-ends");
    let program = directory.write("ends.bn", PROGRAM);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": [{"line": line}]}),
    );
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    let (reason, stack) = client.stopped();
    assert_eq!(
        (reason.as_str(), line_of(&stack[0])),
        ("breakpoint", line),
        "the first stop"
    );
    (client, directory)
}

/// How many times the program stops at a breakpoint at `line`.
fn stops_at(line: u64) -> usize {
    let (mut client, _directory) = stopped_at(line);
    let mut stops = 1;
    client.request("continue", &json!({"threadId": 1}));
    loop {
        let kept = client.events.pop_front();
        let event = kept.unwrap_or_else(|| client.next_message());
        if event["event"] == "stopped" {
            stops += 1;
            client.request("continue", &json!({"threadId": 1}));
        } else if event["event"] == "terminated" {
            return stops;
        }
    }
}

#[test]
fn a_declaration_is_one_stop_and_not_another_when_its_block_ends() {
    assert_eq!(stops_at(ALTERNATIVE), 1, "an alternative");
    assert_eq!(stops_at(OBJECT), 1, "an object");
    assert_eq!(stops_at(EACH_TURN), 2, "one for each turn");
}

#[test]
fn a_destructor_and_a_release_are_still_stops() {
    assert_eq!(stops_at(DESTRUCTOR), 4, "one for each object");
    assert_eq!(stops_at(RELEASE), 1, "the RELEASE statement");
}

/// Stepping over the last statement of a block goes on to the next one.
#[test]
fn a_step_past_the_end_of_a_block_does_not_go_back_to_its_declarations() {
    let (mut client, _directory) = stopped_at(LAST_OF_BLOCK);
    client.request("next", &json!({"threadId": 1}));
    let (reason, stack) = client.stopped();
    assert_eq!(
        (reason.as_str(), line_of(&stack[0])),
        ("step", LOOP),
        "after the block"
    );
}
