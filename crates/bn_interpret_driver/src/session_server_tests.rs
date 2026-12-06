// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The session protocol in process: line framing, protocol errors, `quit`,
//! end of input, a flushed answer per request, state carried between turns,
//! and the end of the session when the client stops reading.

use std::io::{self, Write};
use std::process::ExitCode;

use bn_cli::options::{Options, parse_options};
use serde_json::{Value as JsonValue, json};

use super::serve;
use crate::options::InterpreterOptions;

const TOOL_ERROR: u8 = 2;

/// Every byte written, and the byte count at each flush.
#[derive(Default)]
struct Recorder {
    bytes: Vec<u8>,
    flushed_at: Vec<usize>,
}

impl Write for Recorder {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushed_at.push(self.bytes.len());
        Ok(())
    }
}

/// A client that has gone away: every write fails.
struct Gone;

impl Write for Gone {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

fn session_options() -> (Options, InterpreterOptions) {
    let mut interpreter = InterpreterOptions::default();
    let path = std::env::temp_dir().join(".bn-session.bn");
    let options = parse_options([path.display().to_string()].into_iter(), &mut interpreter)
        .expect("session options");
    (options, interpreter)
}

/// Serves `requests` (one JSON value or raw text per line) and returns the
/// exit status, the parsed responses and the recorder.
fn session(requests: &[String]) -> (ExitCode, Vec<JsonValue>, Recorder) {
    let (options, interpreter) = session_options();
    let input = requests.iter().fold(String::new(), |mut text, line| {
        text.push_str(line);
        text.push('\n');
        text
    });
    let mut recorder = Recorder::default();
    let status = serve(&options, &interpreter, input.as_bytes(), &mut recorder);
    let text = String::from_utf8(recorder.bytes.clone()).expect("UTF-8 responses");
    let responses = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON value per line"))
        .collect();
    (status, responses, recorder)
}

fn request(value: &JsonValue) -> String {
    value.to_string()
}

fn protocol_failure(response: &JsonValue) {
    assert_eq!(response["ok"], false, "{response}");
    let diagnostic = &response["diagnostics"][0];
    assert_eq!(diagnostic["code"], "CONFIG_INVALID", "{response}");
    assert_eq!(diagnostic["phase"], "protocol", "{response}");
    assert!(
        diagnostic["message"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "{response}"
    );
}

#[test]
fn each_request_gets_one_flushed_line_and_end_of_input_ends_the_session() {
    let (status, responses, recorder) = session(&[
        String::new(),
        "   ".to_owned(),
        request(&json!({"action": "arc"})),
        request(&json!({"action": "bindings"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 2, "blank lines get no answer");
    assert_eq!(responses[0]["ok"], true);
    assert!(responses[0]["total_live_objects"].is_number());
    assert_eq!(responses[1]["ok"], true);
    // A flush follows each answer, at the end of its line: the client
    // never waits on an answer held in a buffer.
    let ends: Vec<usize> = recorder
        .bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .map(|(index, _)| index + 1)
        .collect();
    assert_eq!(recorder.flushed_at, ends);
}

#[test]
fn malformed_requests_are_protocol_errors_and_the_session_goes_on() {
    let (status, responses, _) = session(&[
        "{not json".to_owned(),
        request(&json!({"source": "1"})),
        request(&json!({"action": 7})),
        request(&json!({"action": "no-such-action"})),
        request(&json!({"action": "submit", "source": "LET kept AS INTEGER = 4"})),
        request(&json!({"action": "bindings"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 6);
    for response in &responses[..4] {
        protocol_failure(response);
    }
    assert_eq!(responses[4]["ok"], true, "{}", responses[4]);
    let variables = responses[5]["variables"].as_array().expect("variables");
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0]["name"], "kept");
}

#[test]
fn quit_answers_and_leaves_later_requests_unread() {
    let (status, responses, _) = session(&[
        request(&json!({"action": "quit"})),
        request(&json!({"action": "arc"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses, vec![json!({"ok": true})]);
}

#[test]
fn turns_carry_state_and_report_each_failure_kind() {
    let (status, responses, _) = session(&[
        request(&json!({"action": "submit", "source": "LET n AS INTEGER = 20"})),
        request(&json!({"action": "submit", "source": "PRINT n + 1"})),
        request(&json!({"action": "submit", "source": "LET s AS STRING = n"})),
        request(&json!({"action": "submit", "source": "PRINT \"before\"\nPRINT 1 DIV (n - 20)"})),
        request(&json!({"action": "reset"})),
        request(&json!({"action": "submit", "source": "PRINT n"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses[0]["ok"], true, "{}", responses[0]);
    assert_eq!(responses[1]["ok"], true, "{}", responses[1]);
    assert_eq!(responses[1]["stdout"], "21\n");
    // A type error is a compilation failure: nothing runs.
    assert_eq!(responses[2]["ok"], false);
    assert_eq!(responses[2]["exit_code"], 1);
    assert_eq!(responses[2]["stdout"], "");
    assert_eq!(responses[2]["diagnostics"][0]["phase"], "semantic");
    // A runtime failure keeps what the turn printed before it failed.
    assert_eq!(responses[3]["ok"], false);
    assert_eq!(responses[3]["exit_code"], 1);
    assert_eq!(responses[3]["stdout"], "before\n");
    assert_eq!(responses[3]["diagnostics"][0]["phase"], "runtime");
    assert_eq!(responses[3]["diagnostics"][0]["code"], "DIVISION_BY_ZERO");
    // After a reset the earlier binding is gone.
    assert_eq!(responses[4], json!({"ok": true}));
    assert_eq!(responses[5]["ok"], false);
    assert_eq!(responses[5]["diagnostics"][0]["phase"], "semantic");
}

#[test]
fn a_client_that_stops_reading_ends_the_session_with_a_tool_error() {
    let (options, interpreter) = session_options();
    let input = format!("{}\n", json!({"action": "arc"}));
    assert_eq!(
        serve(&options, &interpreter, input.as_bytes(), &mut Gone),
        ExitCode::from(TOOL_ERROR)
    );
    let quit = format!("{}\n", json!({"action": "quit"}));
    assert_eq!(
        serve(&options, &interpreter, quit.as_bytes(), &mut Gone),
        ExitCode::from(TOOL_ERROR)
    );
}

#[test]
fn every_introspection_action_answers_from_the_session() {
    let (status, responses, _) = session(&[
        request(&json!({"action": "classify", "source": "IF x > 0 THEN"})),
        request(&json!({"action": "classify", "source": "LET = = = 1"})),
        request(&json!({"action": "type", "source": "42 * 2"})),
        request(&json!({"action": "ir", "source": "LET v AS INTEGER = 7"})),
        request(&json!({"action": "cfg", "source": "LET v AS INTEGER = 7"})),
        request(&json!({"action": "bench", "source": "1 + 1", "iterations": 3})),
        request(&json!({"action": "complete", "prefix": "FU"})),
        request(&json!({"action": "doc", "symbol": "HOST.Fs"})),
        request(&json!({"action": "policy"})),
        request(&json!({"action": "submit", "source": "LET kept AS INTEGER = 9"})),
        request(&json!({"action": "export"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 11);
    assert_eq!(responses[0]["status"], "incomplete", "{}", responses[0]);
    assert_eq!(responses[1]["status"], "invalid", "{}", responses[1]);
    assert_eq!(responses[2]["type"], "INT32", "{}", responses[2]);
    assert!(
        responses[3]["ir"].as_str().is_some_and(|ir| !ir.is_empty()),
        "{}",
        responses[3]
    );
    assert!(
        responses[4]["blocks"]
            .as_array()
            .is_some_and(|blocks| !blocks.is_empty()),
        "{}",
        responses[4]
    );
    assert_eq!(responses[5]["iterations"], 3, "{}", responses[5]);
    assert!(responses[5]["mean_ns"].is_number(), "{}", responses[5]);
    assert!(
        responses[6]["candidates"]
            .as_array()
            .is_some_and(|all| all.iter().any(|c| c["name"] == "FUNCTION")),
        "{}",
        responses[6]
    );
    assert!(
        responses[7]["methods"]
            .as_array()
            .is_some_and(|all| all.iter().any(|m| m == "Exists")),
        "{}",
        responses[7]
    );
    assert_eq!(responses[8]["policy"]["sandbox"], false, "{}", responses[8]);
    assert_eq!(responses[8]["policy"]["no_filesystem"], false);
    let exported = responses[10]["source"].as_str().expect("exported program");
    assert!(exported.contains("FUNCTION Start() AS VOID"), "{exported}");
    assert!(exported.contains("kept"), "{exported}");
}

/// Serves raw `input` bytes and returns the status and the parsed responses.
fn serve_bytes(input: impl io::BufRead) -> (ExitCode, Vec<JsonValue>) {
    let (options, interpreter) = session_options();
    let mut recorder = Recorder::default();
    let status = serve(&options, &interpreter, input, &mut recorder);
    let text = String::from_utf8(recorder.bytes).expect("UTF-8 responses");
    let responses = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON value per line"))
        .collect();
    (status, responses)
}

#[test]
fn session_server_ends_on_an_oversized_line() {
    use std::io::Read;
    let cap = bn_limits::session::REQUEST_LINE_BYTES;
    let limit = u64::try_from(cap).expect("cap fits u64");
    // One byte past the cap and no newline: the server must stop reading
    // at the cap, answer once and end the session (no later line is read).
    let endless = io::repeat(b' ').take(limit + 1);
    let later = format!("\n{}\n", json!({"action": "arc"}));
    let input = io::BufReader::new(endless.chain(later.as_bytes()));
    let (status, responses) = serve_bytes(input);
    assert_eq!(status, ExitCode::from(TOOL_ERROR));
    assert_eq!(responses.len(), 1, "one answer, then the session ends");
    protocol_failure(&responses[0]);
    let message = responses[0]["diagnostics"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains(&cap.to_string()), "{message}");
}

#[test]
fn a_request_line_at_the_cap_is_served() {
    let cap = bn_limits::session::REQUEST_LINE_BYTES;
    let body = json!({"action": "arc"}).to_string();
    let mut line = " ".repeat(cap - body.len());
    line.push_str(&body);
    assert_eq!(line.len(), cap);
    let input = format!("{line}\n");
    let (status, responses) = serve_bytes(input.as_bytes());
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["ok"], true, "{}", responses[0]);
}

#[test]
fn session_input_is_requested_from_the_client() {
    let (status, responses, _) = session(&[
        request(&json!({"action": "submit", "source": "PRINT INPUT()\nPRINT INPUT()"})),
        request(&json!({"action": "input", "text": "first"})),
        request(&json!({"action": "input", "text": "second"})),
        request(&json!({"action": "bindings"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 4, "{responses:?}");
    // Each INPUT asks once, before the turn answers.
    assert_eq!(responses[0], json!({"event": "input_request"}));
    assert_eq!(responses[1], json!({"event": "input_request"}));
    assert_eq!(responses[2]["ok"], true, "{}", responses[2]);
    assert_eq!(responses[2]["stdout"], "first\nsecond\n");
    // The session goes on after the turn.
    assert_eq!(responses[3]["ok"], true, "{}", responses[3]);
}

#[test]
fn session_input_eof_holds_for_the_rest_of_the_turn() {
    for answer in [
        json!({"action": "input"}),
        json!({"action": "input", "text": "two\nlines"}),
    ] {
        let (status, responses, _) = session(&[
            request(&json!({"action": "submit", "source": "PRINT INPUT()\nPRINT INPUT()"})),
            request(&answer),
            request(&json!({"action": "arc"})),
        ]);
        assert_eq!(status, ExitCode::SUCCESS);
        // One request only: once INPUT gets EOF the turn does not ask again,
        // and `arc` runs after the turn.
        assert_eq!(responses.len(), 3, "{responses:?}");
        assert_eq!(responses[0], json!({"event": "input_request"}));
        assert_eq!(responses[1]["stdout"], "EOF\nEOF\n", "{}", responses[1]);
        assert_eq!(responses[2]["ok"], true, "{}", responses[2]);
    }
}

#[test]
fn another_request_during_input_is_refused_and_gives_eof() {
    let (status, responses, _) = session(&[
        request(&json!({"action": "submit", "source": "PRINT INPUT()"})),
        request(&json!({"action": "arc"})),
        request(&json!({"action": "bindings"})),
    ]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 4, "{responses:?}");
    assert_eq!(responses[0], json!({"event": "input_request"}));
    // `arc` is not run in the middle of a turn.
    protocol_failure(&responses[1]);
    assert_eq!(responses[2]["stdout"], "EOF\n", "{}", responses[2]);
    assert_eq!(responses[3]["ok"], true, "{}", responses[3]);
}

#[test]
fn session_input_at_end_of_input_is_eof() {
    let (status, responses, _) = session(&[request(
        &json!({"action": "submit", "source": "PRINT INPUT()"}),
    )]);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(responses.len(), 2, "{responses:?}");
    assert_eq!(responses[0], json!({"event": "input_request"}));
    assert_eq!(responses[1]["stdout"], "EOF\n");
}
