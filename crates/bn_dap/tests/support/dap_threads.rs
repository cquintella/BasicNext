// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What the tests of the threads of a debugged program share.

use super::dap_client::{Client, TestDirectory, line_of};
use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// How long a test waits for something the program does on its own.
const SOON: Duration = Duration::from_secs(20);

pub(crate) fn launched(source: &str, points: &Value) -> (Client, TestDirectory) {
    launched_with(source, points, &json!([]))
}

/// [`launched`] with the exception `filters` on.
pub(crate) fn launched_with(
    source: &str,
    points: &Value,
    filters: &Value,
) -> (Client, TestDirectory) {
    let directory = TestDirectory::new("dap-threads");
    let program = directory.write("program.bn", source);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": points}),
    );
    client.request("setExceptionBreakpoints", &json!({"filters": filters}));
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    (client, directory)
}

/// The frames of `thread`, the innermost first.
pub(crate) fn stack(client: &mut Client, thread: u64) -> Vec<Value> {
    let answer = client.request("stackTrace", &json!({"threadId": thread}));
    let frames = answer["body"]["stackFrames"].as_array().expect("frames");
    assert_eq!(answer["body"]["totalFrames"], frames.len(), "one page");
    frames.clone()
}

pub(crate) fn name_of(frame: &Value) -> &str {
    frame["name"].as_str().expect("a name")
}

pub(crate) fn number_of(frame: &Value) -> u64 {
    frame["id"].as_u64().expect("a number")
}

/// The number of the thread that runs the task `name`; tasks begin in any order.
pub(crate) fn thread_of(client: &mut Client, name: &str) -> Option<u64> {
    let answer = client.request("threads", &json!({}));
    let threads = answer["body"]["threads"].as_array()?;
    let named = |thread: &&Value| name_of(thread).starts_with(name);
    threads.iter().find(named).map(number_of)
}

/// Whether `thread` is inside a call at `line` that may wait: it has no live
/// objects to show.
pub(crate) fn waits_at(client: &mut Client, thread: u64, line: u64) -> bool {
    let Some(top) = stack(client, thread).first().cloned() else {
        return false;
    };
    let answer = client.request("scopes", &json!({"frameId": number_of(&top)}));
    let scopes = answer["body"]["scopes"].as_array();
    line_of(&top) == line && scopes.is_some_and(|scopes| scopes.len() == 1)
}

/// Pauses the program until `ready` holds for where it stopped.
pub(crate) fn stopped_when<T>(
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

pub(crate) fn leave(client: &mut Client) {
    client.assert_ends_within(|client| {
        client.request("disconnect", &json!({}));
    });
}

/// Launches `source` for a client with a terminal, and is that terminal: it
/// sends and reads nothing until the test does.
pub(crate) fn console(client: &mut Client, directory: &TestDirectory, source: &str) -> TcpStream {
    console_with(client, directory, source, &json!([]))
}

/// [`console`] with the breakpoints `points`.
pub(crate) fn console_with(
    client: &mut Client,
    directory: &TestDirectory,
    source: &str,
    points: &Value,
) -> TcpStream {
    let program = directory.write("ask.bn", source);
    client.request(
        "initialize",
        &json!({"adapterID": "bn", "supportsRunInTerminalRequest": true}),
    );
    client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": points}),
    );
    client.request("launch", &json!({"program": program}));
    let asked = loop {
        let message = client.events.pop_front();
        let message = message.unwrap_or_else(|| client.next_message());
        if message["command"] == "runInTerminal" {
            break message;
        }
    };
    let channel = asked["arguments"]["args"][2].as_str().expect("a channel");
    let text = std::fs::read_to_string(channel).expect("the channel file");
    let (port, secret) = text.split_once('\n').expect("two lines");
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).expect("connect");
    stream.write_all(secret.as_bytes()).expect("the secret");
    client.respond(&asked, true, &json!({}));
    client.request("configurationDone", &json!({}));
    stream
}
