// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What each thread of the debugger shows while the program is stopped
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
use std::time::{Duration, Instant};

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, TestDirectory, line_of};

/// Two tasks that run until `Start` ends, one a call further in, and a `Start`
/// that waits for the first.
const TWO_LOOPS: &str = "ASYNC FUNCTION Turning(own AS INTEGER) AS INTEGER OR Error
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
    RETURN turns
END FUNCTION
FUNCTION Inner(deep AS INTEGER) AS INTEGER
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
    RETURN turns
END FUNCTION
ASYNC FUNCTION Outer(own AS INTEGER) AS INTEGER OR Error
    RETURN Inner(own * 10)
END FUNCTION
FUNCTION Start() AS VOID
    LET note AS STRING = \"waits\"
    LET one AS Task OR Error = ASYNC Turning(7)
    LET two AS Task OR Error = ASYNC Outer(8)
    IF one IS Task THEN
        LET ended AS INTEGER OR Error = AWAIT one(60000)
    END IF
END FUNCTION
";
type Lines = std::ops::RangeInclusive<u64>;
const FIRST_LOOP: Lines = 3..=4;
const SECOND_LOOP: Lines = 10..=11;
const CALL_OF_INNER: u64 = 16;
const AWAIT: u64 = 23;

/// How long a test waits for something the program does on its own.
const SOON: Duration = Duration::from_secs(20);

fn launched(source: &str, points: &Value) -> (Client, TestDirectory) {
    let directory = TestDirectory::new("dap-tasks-state");
    let program = directory.write("state.bn", source);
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

/// The frames of `thread`, the innermost first.
fn stack(client: &mut Client, thread: u64) -> Vec<Value> {
    let answer = client.request("stackTrace", &json!({"threadId": thread}));
    let frames = answer["body"]["stackFrames"].as_array().expect("frames");
    assert_eq!(answer["body"]["totalFrames"], frames.len(), "one page");
    frames.clone()
}

fn name_of(frame: &Value) -> &str {
    frame["name"].as_str().expect("a name")
}

fn number_of(frame: &Value) -> u64 {
    frame["id"].as_u64().expect("a number")
}

/// The scopes of `frame` by name, each with its variables.
fn scopes(client: &mut Client, frame: &Value) -> Vec<(String, Vec<(String, String)>)> {
    let text = |value: &Value| value.as_str().expect("a text").to_owned();
    let answer = client.request("scopes", &json!({"frameId": number_of(frame)}));
    let scopes = answer["body"]["scopes"].as_array().expect("scopes").clone();
    let mut read = Vec::new();
    for scope in &scopes {
        let reference = scope["variablesReference"].as_u64().expect("a reference");
        assert!(i32::try_from(reference).is_ok(), "{reference} past 31 bits");
        let answer = client.request("variables", &json!({"variablesReference": reference}));
        let variables = answer["body"]["variables"].as_array().expect("variables");
        let pairs = variables
            .iter()
            .map(|variable| (text(&variable["name"]), text(&variable["value"])));
        read.push((text(&scope["name"]), pairs.collect()));
    }
    read
}

/// The value of `name` in the `Locals` of `frame`.
fn local(client: &mut Client, frame: &Value, name: &str) -> String {
    let scopes = scopes(client, frame);
    let (_, locals) = scopes
        .iter()
        .find(|(scope, _)| scope == "Locals")
        .expect("Locals");
    let variable = locals.iter().find(|(own, _)| own == name);
    variable
        .unwrap_or_else(|| panic!("{name} in {locals:?}"))
        .1
        .clone()
}

fn evaluated(client: &mut Client, frame: &Value, expression: &str) -> String {
    let asked = json!({"expression": expression, "frameId": number_of(frame)});
    let answer = client.request("evaluate", &asked);
    let text = answer["body"]["result"].as_str();
    text.expect("a result").to_owned()
}

fn refused(client: &mut Client, frame: &Value, expression: &str) -> String {
    let asked = json!({"expression": expression, "frameId": number_of(frame)});
    client.refused("evaluate", &asked)
}

/// The number of the thread that runs the task `name`; tasks begin in any order.
fn thread_of(client: &mut Client, name: &str) -> Option<u64> {
    let answer = client.request("threads", &json!({}));
    let threads = answer["body"]["threads"].as_array()?;
    let named = |thread: &&Value| name_of(thread).starts_with(name);
    threads.iter().find(named).map(number_of)
}

/// Whether `thread` is inside a call at `line` that may wait: it has no live
/// objects to show.
fn waits_at(client: &mut Client, thread: u64, line: u64) -> bool {
    let Some(top) = stack(client, thread).first().cloned() else {
        return false;
    };
    line_of(&top) == line && scopes(client, &top).len() == 1
}

/// The threads of [`TWO_LOOPS`]: that of `Turning`, then that of `Outer`.
type Loops = (u64, u64);

/// Pauses the program until `ready` holds for where it stopped.
fn stopped_when<T>(
    client: &mut Client,
    what: &str,
    mut ready: impl FnMut(&mut Client) -> Option<T>,
) -> T {
    let limit = Instant::now() + SOON;
    loop {
        client.request("pause", &json!({"threadId": 1}));
        let stop = client.event("stopped");
        if let Some(found) = ready(client) {
            return found;
        }
        assert!(Instant::now() < limit, "{what}: not within {SOON:?}");
        let thread = &stop["body"]["threadId"];
        client.request("continue", &json!({"threadId": thread}));
    }
}

/// Lets the program of [`TWO_LOOPS`] run until both tasks turn, and stops it.
fn stopped_in_the_loops(client: &mut Client) -> Loops {
    let loops = stopped_when(client, "both loops and the AWAIT of Start", |client| {
        let first = thread_of(client, "Turning")?;
        let second = thread_of(client, "Outer")?;
        let turns = |client: &mut Client, thread: u64, lines: Lines| {
            let line = stack(client, thread).first().map(line_of);
            line.is_some_and(|line| lines.contains(&line))
        };
        let ready = turns(client, first, FIRST_LOOP)
            && turns(client, second, SECOND_LOOP)
            && waits_at(client, 1, AWAIT);
        ready.then_some((first, second))
    });
    let answer = client.request("stackTrace", &json!({}));
    let first = number_of(&answer["body"]["stackFrames"][0]);
    assert_eq!(first, 1, "the stopped thread has the first numbers");
    loops
}

fn leave(client: &mut Client) {
    client.assert_ends_within(|client| {
        client.request("disconnect", &json!({}));
    });
}

#[test]
fn each_stopped_task_shows_its_own_stack_and_values() {
    let (mut client, _directory) = launched(TWO_LOOPS, &json!([]));
    let (turning, outer) = stopped_in_the_loops(&mut client);
    let first = stack(&mut client, turning);
    let second = stack(&mut client, outer);
    assert_eq!(first.iter().map(name_of).collect::<Vec<_>>(), ["Turning"]);
    assert_eq!(
        second.iter().map(name_of).collect::<Vec<_>>(),
        ["Inner", "Outer"]
    );
    assert_eq!(line_of(&second[1]), CALL_OF_INNER);
    assert_eq!(local(&mut client, &first[0], "own"), "7 AS INT32");
    assert_eq!(local(&mut client, &second[0], "deep"), "80 AS INT32");
    assert_eq!(evaluated(&mut client, &first[0], "own + 1"), "8 AS INT32");
    assert_eq!(
        evaluated(&mut client, &second[0], "deep + 1"),
        "81 AS INT32"
    );
    let caller = refused(&mut client, &second[1], "own");
    assert!(caller.contains("only the frame"), "{caller}");
    leave(&mut client);
}

#[test]
fn frames_of_different_threads_have_different_numbers() {
    let (mut client, _directory) = launched(TWO_LOOPS, &json!([]));
    stopped_in_the_loops(&mut client);
    let read = |client: &mut Client| {
        let frames = [1, 2, 3].map(|thread| stack(client, thread));
        frames.iter().flatten().map(number_of).collect::<Vec<_>>()
    };
    let numbers = read(&mut client);
    let mut distinct = numbers.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 4, "{numbers:?}");
    assert_eq!(
        read(&mut client),
        numbers,
        "the same until the program goes on"
    );
    leave(&mut client);
}

#[test]
fn a_thread_that_waits_shows_where_and_evaluates_nothing() {
    let (mut client, _directory) = launched(TWO_LOOPS, &json!([]));
    stopped_in_the_loops(&mut client);
    let start = stack(&mut client, 1);
    assert_eq!((name_of(&start[0]), line_of(&start[0])), ("Start", AWAIT));
    assert_eq!(local(&mut client, &start[0], "note"), "\"waits\" AS STRING");
    let names = scopes(&mut client, &start[0]);
    let names = names
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Locals"], "no live objects");
    for expression in ["note", ":arc"] {
        let reason = refused(&mut client, &start[0], expression);
        assert!(reason.contains("waits"), "{expression}: {reason}");
    }
    leave(&mut client);
}

/// `Quick` ends its wait of 100 ms while `Start` holds the program.
#[test]
fn a_wait_that_ends_while_the_program_is_stopped_stays_as_it_was() {
    let source = "ASYNC FUNCTION Never() AS INTEGER OR Error
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
    RETURN turns
END FUNCTION
ASYNC FUNCTION Quick(own AS INTEGER) AS INTEGER OR Error
    LET other AS Task OR Error = ASYNC Never()
    LET tries AS INTEGER = 0
    WHILE other IS Task
        LET ended AS INTEGER OR Error = AWAIT other(100)
        tries = tries + 1
    END WHILE
    RETURN own
END FUNCTION
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC Quick(5)
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
END FUNCTION
";
    let (mut client, directory) = launched(source, &json!([]));
    let quick = stopped_when(&mut client, "Quick in its AWAIT", |client| {
        let quick = thread_of(client, "Quick")?;
        waits_at(client, quick, 12).then_some(quick)
    });
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(300) {
        std::thread::yield_now();
    }
    let thread = quick;
    let quick = stack(&mut client, thread);
    assert_eq!((name_of(&quick[0]), line_of(&quick[0])), ("Quick", 12));
    assert_eq!(local(&mut client, &quick[0], "own"), "5 AS INT32");
    let reason = refused(&mut client, &quick[0], "own");
    assert!(reason.contains("waits"), "{reason}");
    let program = directory.join("state.bn").canonicalize().expect("path");
    client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": [{"line": 13}]}),
    );
    client.request("continue", &json!({"threadId": 1}));
    let stop = client.event("stopped");
    assert_eq!(stop["body"]["threadId"], thread, "it goes on: {stop}");
    leave(&mut client);
}

/// A method of what `HOST` gave waits as a call to `HOST` does.
#[test]
fn a_call_to_host_that_has_not_ended_is_a_wait() {
    let source = "IMPORT HOST.Net AS Net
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
        LET peer AS Net.TCPStream OR Error = listener.Accept(200)
    END WHILE
    RETURN 3
END FUNCTION
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC Listen(5)
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
END FUNCTION
";
    let (mut client, _directory) = launched(source, &json!([]));
    let listen = stopped_when(&mut client, "Listen in its Accept", |client| {
        let listen = thread_of(client, "Listen")?;
        waits_at(client, listen, 14).then_some(listen)
    });
    let top = stack(&mut client, listen);
    assert_eq!(local(&mut client, &top[0], "own"), "5 AS INT32");
    let reason = refused(&mut client, &top[0], "own");
    assert!(reason.contains("waits"), "{reason}");
    leave(&mut client);
}
