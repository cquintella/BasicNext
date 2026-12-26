// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A DAP client for the integration tests: each request goes through a
//! pipe to `run_session`, here or in a `bni dap` process, and every response
//! and event is read back from its output, never from the adapter's state.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long one response or event may take.
pub(crate) const MESSAGE_WAIT: Duration = Duration::from_secs(30);
/// How long the adapter may take to end after the client goes away.
pub(crate) const END_WAIT: Duration = Duration::from_secs(5);
/// How long a looping program runs before the client goes away.
pub(crate) const RUN_BEFORE_DISCONNECT: Duration = Duration::from_millis(300);

#[path = "../../../../tests/support/test_directory.rs"]
mod test_directory;

pub(crate) use test_directory::TestDirectory;

impl TestDirectory {
    /// Writes `source` to `name` and returns its canonical path, the
    /// path the adapter reports for the module.
    pub(crate) fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.join(name);
        std::fs::write(&path, source).expect("write program");
        path.canonicalize().expect("canonical program path")
    }
}

/// One DAP client of an adapter.
pub(crate) struct Client {
    pub(crate) requests: Option<Box<dyn Write + Send>>,
    pub(crate) messages: Receiver<Value>,
    pub(crate) events: VecDeque<Value>,
    pub(crate) sequence: u64,
    pub(crate) adapter: Option<JoinHandle<Result<(), String>>>,
    pub(crate) ended: Receiver<()>,
}

impl Client {
    /// A client of `run_session` on a thread of its own.
    pub(crate) fn start() -> Self {
        let (client, read) = Self::start_unread();
        read.send(()).expect("the reader waits");
        client
    }

    /// [`Client::start`], but nothing the adapter sends is read until the
    /// test sends to the channel.
    pub(crate) fn start_unread() -> (Self, Sender<()>) {
        let (request_reader, requests) = std::io::pipe().expect("request pipe");
        let (output_reader, output) = std::io::pipe().expect("output pipe");
        let (ended_sender, ended) = channel();
        let adapter = std::thread::spawn(move || {
            let result = bn_dap::run_session(BufReader::new(request_reader), output);
            let _ = ended_sender.send(());
            result
        });
        let (read, reads) = channel();
        let client = Self::over(requests, output_reader, Some(adapter), ended, reads);
        (client, read)
    }

    /// A client of the adapter `process` runs, which ends with its input.
    pub(crate) fn of_process(process: &mut std::process::Child) -> Self {
        let requests = process.stdin.take().expect("the adapter's input");
        let output = process.stdout.take().expect("the adapter's output");
        let (read, reads) = channel();
        read.send(()).expect("the reader waits");
        Self::over(requests, output, None, channel().1, reads)
    }

    fn over(
        requests: impl Write + Send + 'static,
        output_reader: impl std::io::Read + Send + 'static,
        adapter: Option<JoinHandle<Result<(), String>>>,
        ended: Receiver<()>,
        reads: Receiver<()>,
    ) -> Self {
        let (sender, messages) = channel();
        std::thread::spawn(move || {
            if reads.recv().is_err() {
                return;
            }
            let mut output_reader = BufReader::new(output_reader);
            while let Some(message) = read_frame(&mut output_reader) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            requests: Some(Box::new(requests)),
            messages,
            events: VecDeque::new(),
            sequence: 0,
            adapter,
            ended,
        }
    }

    pub(crate) fn send(&mut self, command: &str, arguments: &Value) -> u64 {
        self.sequence += 1;
        let payload = serde_json::to_vec(&json!({
            "seq": self.sequence,
            "type": "request",
            "command": command,
            "arguments": arguments,
        }))
        .expect("encode request");
        let requests = self.requests.as_mut().expect("the client is connected");
        write!(requests, "Content-Length: {}\r\n\r\n", payload.len()).expect("write header");
        requests.write_all(&payload).expect("write request");
        self.sequence
    }

    pub(crate) fn next_message(&self) -> Value {
        match self.messages.recv_timeout(MESSAGE_WAIT) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => panic!("no DAP message in {MESSAGE_WAIT:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the adapter closed its output"),
        }
    }

    /// Sends `command` and returns its successful response; events that
    /// arrive first are kept for [`Client::event`].
    pub(crate) fn request(&mut self, command: &str, arguments: &Value) -> Value {
        let sequence = self.send(command, arguments);
        loop {
            let message = self.next_message();
            if message["type"] == "response" && message["request_seq"] == sequence {
                assert_eq!(message["success"], true, "{command} failed: {message}");
                return message;
            }
            self.events.push_back(message);
        }
    }

    /// Sends `command`, which the adapter must refuse, and returns why.
    pub(crate) fn refused(&mut self, command: &str, arguments: &Value) -> String {
        let sequence = self.send(command, arguments);
        loop {
            let message = self.next_message();
            if message["type"] == "response" && message["request_seq"] == sequence {
                assert_eq!(message["success"], false, "{command} succeeded: {message}");
                return message["message"].as_str().expect("a message").to_owned();
            }
            self.events.push_back(message);
        }
    }

    /// Answers the adapter's `request` (a reverse request such as
    /// `runInTerminal`).
    pub(crate) fn respond(&mut self, request: &Value, success: bool, body: &Value) {
        self.sequence += 1;
        let payload = serde_json::to_vec(&json!({
            "seq": self.sequence,
            "type": "response",
            "request_seq": request["seq"],
            "command": request["command"],
            "success": success,
            "body": body,
        }))
        .expect("encode response");
        let requests = self.requests.as_mut().expect("the client is connected");
        write!(requests, "Content-Length: {}\r\n\r\n", payload.len()).expect("write header");
        requests.write_all(&payload).expect("write response");
    }

    /// The next `name` event; earlier events of other names are dropped.
    pub(crate) fn event(&mut self, name: &str) -> Value {
        while let Some(event) = self.events.pop_front() {
            if event["event"] == name {
                return event;
            }
        }
        loop {
            let message = self.next_message();
            if message["event"] == name {
                return message;
            }
        }
    }

    /// Waits for the next stop and returns its reason and the stack.
    pub(crate) fn stopped(&mut self) -> (String, Vec<Value>) {
        let event = self.event("stopped");
        let reason = event["body"]["reason"]
            .as_str()
            .expect("stop reason")
            .to_owned();
        let stack = self.request("stackTrace", &json!({"threadId": 1}));
        let frames = stack["body"]["stackFrames"]
            .as_array()
            .expect("frames")
            .clone();
        (reason, frames)
    }

    /// Launches `program`, optionally stopping on entry, after setting
    /// `breakpoints` (file and lines).
    pub(crate) fn launch(
        &mut self,
        program: &Path,
        stop_on_entry: bool,
        breakpoints: &[(&Path, &[u64])],
    ) {
        self.request("initialize", &json!({"adapterID": "bn"}));
        for (file, lines) in breakpoints {
            let lines: Vec<Value> = lines.iter().map(|line| json!({"line": line})).collect();
            self.request(
                "setBreakpoints",
                &json!({"source": {"path": file}, "breakpoints": lines}),
            );
        }
        self.request(
            "launch",
            &json!({"program": program, "stopOnEntry": stop_on_entry}),
        );
        self.request("configurationDone", &json!({}));
    }

    /// Asserts the adapter ends within [`END_WAIT`] once `go_away` ran,
    /// and that `run_session` returned success.
    pub(crate) fn assert_ends_within(&mut self, go_away: impl FnOnce(&mut Self)) {
        let started = Instant::now();
        go_away(self);
        match self.ended.recv_timeout(END_WAIT) {
            Ok(()) => {}
            Err(error) => panic!(
                "the adapter still runs {:?} after the client went away ({error})",
                started.elapsed()
            ),
        }
        let result = self
            .adapter
            .take()
            .expect("adapter")
            .join()
            .expect("adapter thread");
        assert_eq!(result, Ok(()), "run_session ends cleanly");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing the requests ends the session; a test that failed
        // before that does not leave the adapter thread waiting.
        self.requests = None;
    }
}

/// One framed message, or `None` at the end of the output.
pub(crate) fn read_frame(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.parse::<usize>().ok();
        }
    }
    let mut payload = vec![0; length?];
    reader.read_exact(&mut payload).ok()?;
    serde_json::from_slice(&payload).ok()
}

pub(crate) fn line_of(frame: &Value) -> u64 {
    frame["line"].as_u64().expect("frame line")
}
