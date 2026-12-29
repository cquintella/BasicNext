// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A `pause` (ide-tooling.md, "Threads"): of a program that is stopped it does
//! nothing, and with every thread at a wait it stops the program at once.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;
#[path = "support/dap_threads.rs"]
#[allow(dead_code, reason = "each test file uses part of the helpers")]
mod dap_threads;

use dap_client::{Client, TestDirectory, line_of};
use dap_threads::{
    console, launched, leave, name_of, number_of, stack, stopped_when, thread_of, waits_at,
};

const LINES: &str = "FUNCTION Start() AS VOID
    PRINT 1
    PRINT 2
    PRINT 3
    PRINT 4
END FUNCTION
";

const LOOP: &str = "FUNCTION Start() AS VOID
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
END FUNCTION
";

/// `Listen` waits a minute for a peer, `Middle` for `Listen`, `Start` for
/// `Middle`.
const THREE_WAITS: &str = "IMPORT HOST.Net AS Net
ASYNC FUNCTION Listen(own AS INTEGER) AS INTEGER OR Error
    LET address AS Net.Address OR Error = Net.Address.Parse(\"127.0.0.1\")
    IF address IS Error THEN
        RETURN 1
    END IF
    LET place AS Net.Endpoint OR Error = Net.Endpoint.Create(address, 0)
    IF place IS Error THEN
        RETURN 2
    END IF
    LET places AS Net.Endpoint[1] = [place]
    LET listener AS Net.TCPListener OR Error = Net.TCPListen(places, 1)
    WHILE listener IS Net.TCPListener
        LET peer AS Net.TCPStream OR Error = listener.Accept(60000)
    END WHILE
    RETURN 3
END FUNCTION
ASYNC FUNCTION Middle(note AS INTEGER) AS INTEGER OR Error
    LET task AS Task OR Error = ASYNC(Listen, 5)
    IF task IS Task THEN
        LET ended AS INTEGER OR Error = AWAIT(task, 60000)
    END IF
    RETURN 4
END FUNCTION
FUNCTION Start() AS VOID
    LET own AS INTEGER = 6
    LET task AS Task OR Error = ASYNC(Middle, 7)
    IF task IS Task THEN
        LET ended AS INTEGER OR Error = AWAIT(task, 60000)
    END IF
END FUNCTION
";
const ACCEPT: u64 = 14;
const MIDDLE_AWAIT: u64 = 21;
const START_AWAIT: u64 = 29;

/// The value of `name` that `frame` lists.
fn local(client: &mut Client, frame: &Value, name: &str) -> String {
    let scopes = client.request("scopes", &json!({"frameId": number_of(frame)}));
    let reference = scopes["body"]["scopes"][0]["variablesReference"].clone();
    let answer = client.request("variables", &json!({"variablesReference": reference}));
    let variables = answer["body"]["variables"].as_array().expect("variables");
    let found = variables.iter().find(|variable| variable["name"] == name);
    let value = found.and_then(|variable| variable["value"].as_str());
    value
        .unwrap_or_else(|| panic!("{name} in {answer}"))
        .to_owned()
}

/// Whether the program stops before it ends, and at which line.
fn next_stop(client: &mut Client) -> Option<(String, u64)> {
    loop {
        let message = client.events.pop_front();
        let message = message.unwrap_or_else(|| client.next_message());
        if message["event"] == "terminated" {
            return None;
        }
        if message["event"] == "stopped" {
            let reason = message["body"]["reason"].as_str().unwrap_or_default();
            let line = line_of(&stack(client, 1)[0]);
            return Some((reason.to_owned(), line));
        }
    }
}

#[test]
fn a_pause_of_a_stopped_program_does_nothing() {
    let points = json!([{"line": 2}, {"line": 4}]);
    let (mut client, _directory) = launched(LINES, &points);
    for line in [2, 4] {
        assert_eq!(next_stop(&mut client), Some(("breakpoint".into(), line)));
        client.request("pause", &json!({"threadId": 1}));
        client.request("continue", &json!({"threadId": 1}));
    }
    assert_eq!(next_stop(&mut client), None, "it runs to the end");
}

#[test]
fn a_pause_of_a_running_program_stops_it() {
    let (mut client, _directory) = launched(LOOP, &json!([{"line": 2}]));
    assert_eq!(next_stop(&mut client), Some(("breakpoint".into(), 2)));
    client.request("continue", &json!({"threadId": 1}));
    for _ in 0..3 {
        client.request("pause", &json!({"threadId": 1}));
        let (reason, line) = next_stop(&mut client).expect("a stop");
        assert_eq!(reason, "pause");
        assert!((2..=4).contains(&line), "line {line}");
        client.request("continue", &json!({"threadId": 1}));
    }
    leave(&mut client);
}

#[test]
fn a_pause_stops_three_threads_at_their_waits() {
    let (mut client, _directory) = launched(THREE_WAITS, &json!([]));
    // Each wait lasts a minute, more than a client waits for one message.
    let (middle, listen) = stopped_when(&mut client, "every thread at its wait", |client| {
        let middle = thread_of(client, "Middle")?;
        let listen = thread_of(client, "Listen")?;
        let waits = waits_at(client, 1, START_AWAIT)
            && waits_at(client, middle, MIDDLE_AWAIT)
            && waits_at(client, listen, ACCEPT);
        waits.then_some((middle, listen))
    });
    for _ in 0..2 {
        for (thread, name, line, local_name, value) in [
            (1, "Start", START_AWAIT, "own", "6 AS INT32"),
            (middle, "Middle", MIDDLE_AWAIT, "note", "7 AS INT32"),
            (listen, "Listen", ACCEPT, "own", "5 AS INT32"),
        ] {
            let frames = stack(&mut client, thread);
            assert_eq!((name_of(&frames[0]), line_of(&frames[0])), (name, line));
            assert_eq!(local(&mut client, &frames[0], local_name), value, "{name}");
            let asked = json!({"expression": local_name, "frameId": number_of(&frames[0])});
            let reason = client.refused("evaluate", &asked);
            assert!(reason.contains("waits"), "{name}: {reason}");
        }
        let reason = client.refused("evaluate", &json!({"expression": "own"}));
        assert!(reason.contains("waits"), "without a frame: {reason}");
        client.request("continue", &json!({"threadId": 1}));
        client.request("pause", &json!({"threadId": 1}));
        let stop = client.event("stopped");
        assert_eq!(stop["body"]["reason"], "pause", "{stop}");
        assert_eq!(stop["body"]["threadId"], 1, "the first thread: {stop}");
    }
}

/// The pause comes while `Start` is still on its way to its wait.
#[test]
fn a_pause_before_the_wait_begins_stops_too() {
    let source = "IMPORT HOST.Net AS Net
FUNCTION Start() AS VOID
    LET address AS Net.Address OR Error = Net.Address.Parse(\"127.0.0.1\")
    IF address IS Error THEN
        RETURN
    END IF
    LET place AS Net.Endpoint OR Error = Net.Endpoint.Create(address, 0)
    IF place IS Error THEN
        RETURN
    END IF
    LET places AS Net.Endpoint[1] = [place]
    LET listener AS Net.TCPListener OR Error = Net.TCPListen(places, 1)
    IF listener IS Net.TCPListener THEN
        LET peer AS Net.TCPStream OR Error = listener.Accept(60000)
    END IF
END FUNCTION
";
    let (mut client, _directory) = launched(source, &json!([{"line": ACCEPT}]));
    assert_eq!(next_stop(&mut client), Some(("breakpoint".into(), ACCEPT)));
    for _ in 0..20 {
        client.send("continue", &json!({"threadId": 1}));
        client.send("pause", &json!({"threadId": 1}));
        assert_eq!(next_stop(&mut client), Some(("pause".into(), ACCEPT)));
    }
    assert!(waits_at(&mut client, 1, ACCEPT), "the only thread waits");
}

#[test]
fn a_pause_stops_a_program_that_waits_for_input() {
    let source = "FUNCTION Start() AS VOID
    LET own AS INTEGER = 6
    PRINT INPUT()
END FUNCTION
";
    let directory = TestDirectory::new("dap-pause-input");
    let mut client = Client::start();
    let mut console = console(&mut client, &directory, source);
    stopped_when(&mut client, "Start at its INPUT", |client| {
        waits_at(client, 1, 3).then_some(())
    });
    let frames = stack(&mut client, 1);
    assert_eq!(local(&mut client, &frames[0], "own"), "6 AS INT32");
    console.write_all(b"Ana\n").expect("a line");
    client.request("continue", &json!({"threadId": 1}));
    let mut shown = String::new();
    let mut console = BufReader::new(console);
    console.read_line(&mut shown).expect("the output");
    assert_eq!(shown, "Ana\n");
    assert_eq!(next_stop(&mut client), None, "it runs to the end");
}
