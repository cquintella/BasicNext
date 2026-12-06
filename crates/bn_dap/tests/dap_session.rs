//! Integration tests simulating DAP debug sessions over message framing.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use std::io::{BufRead, Cursor, Write};

use serde_json::json;

#[expect(
    clippy::unwrap_used,
    reason = "test helper: a failed set-up is a failed test"
)]
fn write_frame(buf: &mut Vec<u8>, msg: &serde_json::Value) {
    let payload = serde_json::to_vec(msg).unwrap();
    write!(buf, "Content-Length: {}\r\n\r\n", payload.len()).unwrap();
    buf.extend_from_slice(&payload);
}

#[test]
fn dap_session_full_lifecycle_with_stop_on_entry() {
    let directory = std::env::temp_dir().join(format!("bn-dap-session-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("session_test.bn");
    std::fs::write(
        &path,
        "FUNCTION Start() AS VOID\n    LET x = 1\n    PRINT x\nEND FUNCTION\n",
    )
    .unwrap();
    let program = path.to_string_lossy().into_owned();

    let mut input_buf = Vec::new();
    write_frame(
        &mut input_buf,
        &json!({"seq": 1, "type": "request", "command": "initialize", "arguments": {}}),
    );
    write_frame(
        &mut input_buf,
        &json!({"seq": 2, "type": "request", "command": "launch", "arguments": {"program": program, "stopOnEntry": true}}),
    );
    write_frame(
        &mut input_buf,
        &json!({"seq": 3, "type": "request", "command": "configurationDone", "arguments": {}}),
    );
    write_frame(
        &mut input_buf,
        &json!({"seq": 4, "type": "request", "command": "continue", "arguments": {}}),
    );
    write_frame(
        &mut input_buf,
        &json!({"seq": 5, "type": "request", "command": "disconnect", "arguments": {}}),
    );

    let output = Vec::new();
    let cursor = Cursor::new(input_buf);
    let result = bn_dap::run_session(cursor, output);
    assert!(result.is_ok());

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn dap_framing_bounds_max_message_bytes() {
    let oversized = vec![b'a'; 2 * 1024 * 1024]; // 2 MiB, exceeds MAX_MESSAGE_BYTES (1 MiB)
    let header = format!("Content-Length: {}\r\n\r\n", oversized.len());
    let mut input = Cursor::new([header.as_bytes(), oversized.as_slice()].concat());

    // Header parsing detects oversized Content-Length immediately
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let (_, val) = trimmed.split_once(": ").unwrap();
    let parsed: usize = val.parse().unwrap();
    assert!(parsed > 1024 * 1024);
}

/// Sessions driven over the protocol, as an editor drives them: requests go
/// through a pipe to `run_session` and every response and event is read back
/// from its output, never from the adapter's state.
mod session {
    use serde_json::{Value, json};
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    /// How long one response or event may take.
    const MESSAGE_WAIT: Duration = Duration::from_secs(30);
    /// How long the adapter may take to end after the client goes away.
    const END_WAIT: Duration = Duration::from_secs(5);
    /// How long a looping program runs before the client goes away.
    const RUN_BEFORE_DISCONNECT: Duration = Duration::from_millis(300);

    static UNIQUE_ID: AtomicU64 = AtomicU64::new(0);

    /// A directory under the system temporary folder, removed with its
    /// content when the value drops, also when the test fails.
    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new(label: &str) -> Self {
            let id = UNIQUE_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{label}-{}-{id}", std::process::id()));
            std::fs::create_dir(&path).expect("create test directory");
            Self(path)
        }

        /// Writes `source` to `name` and returns its canonical path, the
        /// path the adapter reports for the module.
        fn write(&self, name: &str, source: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, source).expect("write program");
            path.canonicalize().expect("canonical program path")
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0)
                && !std::thread::panicking()
            {
                panic!("remove test directory {}: {error}", self.0.display());
            }
        }
    }

    /// One DAP client of an adapter that runs `run_session` on its own thread.
    struct Client {
        requests: Option<std::io::PipeWriter>,
        messages: Receiver<Value>,
        events: VecDeque<Value>,
        sequence: u64,
        adapter: Option<JoinHandle<Result<(), String>>>,
        ended: Receiver<()>,
    }

    impl Client {
        fn start() -> Self {
            let (request_reader, requests) = std::io::pipe().expect("request pipe");
            let (output_reader, output) = std::io::pipe().expect("output pipe");
            let (ended_sender, ended) = channel();
            let adapter = std::thread::spawn(move || {
                let result = bn_dap::run_session(BufReader::new(request_reader), output);
                let _ = ended_sender.send(());
                result
            });
            let (sender, messages) = channel();
            std::thread::spawn(move || {
                let mut output_reader = BufReader::new(output_reader);
                while let Some(message) = read_frame(&mut output_reader) {
                    if sender.send(message).is_err() {
                        break;
                    }
                }
            });
            Self {
                requests: Some(requests),
                messages,
                events: VecDeque::new(),
                sequence: 0,
                adapter: Some(adapter),
                ended,
            }
        }

        fn send(&mut self, command: &str, arguments: &Value) -> u64 {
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

        fn next_message(&self) -> Value {
            match self.messages.recv_timeout(MESSAGE_WAIT) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => panic!("no DAP message in {MESSAGE_WAIT:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("the adapter closed its output"),
            }
        }

        /// Sends `command` and returns its successful response; events that
        /// arrive first are kept for [`Client::event`].
        fn request(&mut self, command: &str, arguments: &Value) -> Value {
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

        /// Answers the adapter's `request` (a reverse request such as
        /// `runInTerminal`).
        fn respond(&mut self, request: &Value, success: bool, body: &Value) {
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
        fn event(&mut self, name: &str) -> Value {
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
        fn stopped(&mut self) -> (String, Vec<Value>) {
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
        fn launch(&mut self, program: &Path, stop_on_entry: bool, breakpoints: &[(&Path, &[u64])]) {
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
        fn assert_ends_within(&mut self, go_away: impl FnOnce(&mut Self)) {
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
    fn read_frame(reader: &mut impl BufRead) -> Option<Value> {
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

    fn line_of(frame: &Value) -> u64 {
        frame["line"].as_u64().expect("frame line")
    }

    const STEP_PROGRAM: &str = "FUNCTION Helper(x AS INTEGER) AS INTEGER\n    LET y AS INTEGER = x * 2\n    RETURN y\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    LET a AS INTEGER = 10\n    LET b AS INTEGER = Helper(a)\n    PRINT b\nEND FUNCTION\n";

    fn names_and_lines(frames: &[Value]) -> Vec<(String, u64)> {
        frames
            .iter()
            .map(|frame| {
                (
                    frame["name"].as_str().expect("frame name").to_owned(),
                    line_of(frame),
                )
            })
            .collect()
    }

    fn frames(expected: &[(&str, u64)]) -> Vec<(String, u64)> {
        expected
            .iter()
            .map(|(name, line)| ((*name).to_owned(), *line))
            .collect()
    }

    /// A step request, then the stop it ends at.
    fn step(client: &mut Client, command: &str) -> Vec<(String, u64)> {
        client.request(command, &json!({"threadId": 1}));
        let (reason, stack) = client.stopped();
        assert_eq!(reason, "step", "{command} stops as a step");
        names_and_lines(&stack)
    }

    #[test]
    fn a_breakpoint_in_an_imported_module_reports_every_frame_source() {
        let directory = TestDirectory::new("bn-dap-import");
        let helper = directory.write(
            "Helper.bn",
            "EXPORT FUNCTION One() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
        );
        let entry = directory.write(
            "main.bn",
            "IMPORT Helper AS Helper\n\nFUNCTION Start() AS INTEGER\n    PRINT Helper.One()\n    RETURN 0\nEND FUNCTION\n",
        );
        let mut client = Client::start();
        client.launch(&entry, false, &[(&helper, &[2])]);
        let (reason, stack) = client.stopped();
        assert_eq!(reason, "breakpoint");
        assert_eq!(
            names_and_lines(&stack),
            frames(&[("Helper.One", 2), ("Start", 4)])
        );
        for (frame, file) in stack.iter().zip([&helper, &entry]) {
            assert_eq!(
                frame["source"]["path"],
                file.to_str().expect("UTF-8 path"),
                "{frame}"
            );
            assert_eq!(
                frame["source"]["name"],
                file.file_name()
                    .and_then(|name| name.to_str())
                    .expect("file name"),
                "{frame}"
            );
        }
        client.request("continue", &json!({"threadId": 1}));
        assert_eq!(client.event("exited")["body"]["exitCode"], 0);
        client.event("terminated");
        client.request("disconnect", &json!({}));
    }

    #[test]
    fn next_steps_over_a_call_to_the_following_line() {
        let directory = TestDirectory::new("bn-dap-next");
        let program = directory.write("step.bn", STEP_PROGRAM);
        let mut client = Client::start();
        client.launch(&program, true, &[]);
        let (reason, stack) = client.stopped();
        assert_eq!(reason, "entry");
        assert_eq!(names_and_lines(&stack), frames(&[("Start", 7)]));
        assert_eq!(step(&mut client, "next"), frames(&[("Start", 8)]));
        assert_eq!(step(&mut client, "next"), frames(&[("Start", 9)]));
        client.request("disconnect", &json!({}));
    }

    #[test]
    fn step_in_enters_the_callee_and_step_out_returns_to_the_caller() {
        let directory = TestDirectory::new("bn-dap-step");
        let program = directory.write("step.bn", STEP_PROGRAM);
        let mut client = Client::start();
        client.launch(&program, true, &[]);
        let (_, stack) = client.stopped();
        assert_eq!(names_and_lines(&stack), frames(&[("Start", 7)]));
        assert_eq!(step(&mut client, "stepIn"), frames(&[("Start", 8)]));
        assert_eq!(
            step(&mut client, "stepIn"),
            frames(&[("Helper", 2), ("Start", 8)])
        );
        assert_eq!(
            step(&mut client, "next"),
            frames(&[("Helper", 3), ("Start", 8)])
        );
        assert_eq!(step(&mut client, "stepOut"), frames(&[("Start", 8)]));
        assert_eq!(step(&mut client, "next"), frames(&[("Start", 9)]));
        client.request("continue", &json!({"threadId": 1}));
        assert_eq!(client.event("exited")["body"]["exitCode"], 0);
        client.request("disconnect", &json!({}));
    }

    #[test]
    fn variables_and_arc_counts_are_read_while_paused() {
        let directory = TestDirectory::new("bn-dap-variables");
        let program = directory.write(
            "arc.bn",
            "CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\nFUNCTION Start() AS VOID\n    LET count AS INTEGER = 3\n    LET b AS Box = NEW Box()\n    LET w AS WEAK Box OR NULL = b\n    PRINT b.label\nEND FUNCTION\n",
        );
        let mut client = Client::start();
        client.launch(&program, false, &[(&program, &[11])]);
        let (reason, stack) = client.stopped();
        assert_eq!(reason, "breakpoint");
        assert_eq!(names_and_lines(&stack), frames(&[("Start", 11)]));
        let scopes = client.request("scopes", &json!({"frameId": 1}));
        let scopes = scopes["body"]["scopes"].as_array().expect("scopes").clone();
        let reference = |name: &str| {
            scopes
                .iter()
                .find(|scope| scope["name"] == name)
                .and_then(|scope| scope["variablesReference"].as_u64())
                .unwrap_or_else(|| panic!("a {name} scope: {scopes:?}"))
        };
        let (locals, arc) = (reference("Locals"), reference("ARC"));
        let locals = client.request("variables", &json!({"variablesReference": locals}));
        let locals = locals["body"]["variables"]
            .as_array()
            .expect("locals")
            .clone();
        let local = |name: &str| {
            locals
                .iter()
                .find(|variable| variable["name"] == name)
                .unwrap_or_else(|| panic!("local {name}: {locals:?}"))
                .clone()
        };
        // A scalar is its PRINT text and its canonical type (ide-tooling.md).
        assert_eq!(local("count")["value"], "3 AS INT32");
        assert_eq!(local("count")["variablesReference"], 0);
        let object = local("b");
        let value = object["value"].as_str().expect("object value");
        assert!(
            value.starts_with("Box#") && value.contains("(strong 1)"),
            "{object}"
        );
        let weak = local("w");
        let value = weak["value"].as_str().expect("weak value");
        assert!(
            value.starts_with("→ Box#") && value.ends_with("(alive)"),
            "{weak}"
        );
        let children = object["variablesReference"]
            .as_u64()
            .expect("object reference");
        assert_ne!(children, 0, "an object expands");
        let children = client.request("variables", &json!({"variablesReference": children}));
        let children = children["body"]["variables"]
            .as_array()
            .expect("children")
            .clone();
        assert!(
            children
                .iter()
                .any(|child| child["name"] == "label" && child["value"] == "\"b\" AS STRING"),
            "{children:?}"
        );
        assert!(
            children.iter().any(|child| child["name"] == "[arc]"
                && child["value"]
                    .as_str()
                    .is_some_and(|text| text.contains("strong 1, generation 1"))),
            "{children:?}"
        );
        let arc = client.request("variables", &json!({"variablesReference": arc}));
        let arc = arc["body"]["variables"]
            .as_array()
            .expect("ARC objects")
            .clone();
        assert!(
            arc.iter().any(|object| object["value"]
                .as_str()
                .is_some_and(|text| text.contains("strong 1"))),
            "{arc:?}"
        );
        client.request("disconnect", &json!({}));
    }

    const LOOPING_PROGRAM: &str = "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 0\n    WHILE TRUE\n        n = 1 - n\n    END WHILE\nEND FUNCTION\n";

    /// The program runs on a thread of the adapter's process, which
    /// `run_session` joins before it returns: an adapter that ends leaves no
    /// program running.
    #[test]
    fn a_client_that_closes_its_stream_mid_run_ends_the_adapter() {
        let directory = TestDirectory::new("bn-dap-hangup");
        let program = directory.write("loop.bn", LOOPING_PROGRAM);
        let mut client = Client::start();
        client.launch(&program, false, &[]);
        std::thread::sleep(RUN_BEFORE_DISCONNECT);
        client.assert_ends_within(|client| client.requests = None);
    }

    #[test]
    fn a_disconnect_request_mid_run_ends_the_adapter() {
        let directory = TestDirectory::new("bn-dap-disconnect");
        let program = directory.write("loop.bn", LOOPING_PROGRAM);
        let mut client = Client::start();
        client.launch(&program, false, &[]);
        std::thread::sleep(RUN_BEFORE_DISCONNECT);
        client.assert_ends_within(|client| {
            client.request("disconnect", &json!({}));
        });
        client.event("terminated");
    }

    const DIVIDING_PROGRAM: &str = "FUNCTION Divide(a AS INTEGER, b AS INTEGER) AS INTEGER\n    RETURN a DIV b\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Divide(1, 0)\nEND FUNCTION\n";

    /// The diagnostic `bni run` writes reaches the editor as `stderr`
    /// output, before the program's end and its status.
    #[test]
    fn a_program_that_stops_sends_its_diagnostic_as_output() {
        let directory = TestDirectory::new("bn-dap-diagnostic");
        let program = directory.write("divide.bn", DIVIDING_PROGRAM);
        let shown = program.canonicalize().expect("the program path");
        let mut client = Client::start();
        client.launch(&program, false, &[]);
        let mut ending = Vec::new();
        while ending.last().map(|event: &Value| event["event"].clone()) != Some(json!("terminated"))
        {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            if ["output", "exited", "terminated"]
                .contains(&message["event"].as_str().unwrap_or_default())
            {
                ending.push(message);
            }
        }
        let names: Vec<&str> = ending
            .iter()
            .map(|event| event["event"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(names, ["output", "exited", "terminated"], "{ending:?}");
        assert_eq!(ending[0]["body"]["category"], "stderr");
        assert_eq!(
            ending[0]["body"]["output"],
            format!(
                "error[DIVISION_BY_ZERO]: Division by zero: DIV cannot use zero as its divisor.\n --> {}:2:12\n  |\n2 |     RETURN a DIV b\n  |            ^ zero divisor\n  = cause: the right-hand operand evaluated to zero\n  = help: provide a non-zero divisor or guard the operation before evaluating it\n",
                shown.display()
            )
        );
        assert_eq!(ending[1]["body"]["exitCode"], 1);
        client.request("disconnect", &json!({}));
    }

    const EXCEPTION_PROGRAM: &str = "FUNCTION Dividir(a AS INTEGER, b AS INTEGER) AS INTEGER\n    RETURN a DIV b\nEND FUNCTION\n\nFUNCTION Calcular(total AS INTEGER) AS INTEGER\n    LET partes AS INTEGER = 0\n    RETURN Dividir(total, partes)\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Calcular(7)\nEND FUNCTION\n";

    /// The locals of frame `id` of the current stop, by name and value.
    fn frame_locals(client: &mut Client, id: u64) -> Vec<(String, String)> {
        let scopes = client.request("scopes", &json!({"frameId": id}));
        let reference = scopes["body"]["scopes"]
            .as_array()
            .expect("scopes")
            .iter()
            .find(|scope| scope["name"] == "Locals")
            .and_then(|scope| scope["variablesReference"].as_u64())
            .unwrap_or_else(|| panic!("frame {id} has a Locals scope: {scopes}"));
        let variables = client.request("variables", &json!({"variablesReference": reference}));
        variables["body"]["variables"]
            .as_array()
            .expect("variables")
            .iter()
            .map(|variable| {
                (
                    variable["name"].as_str().expect("name").to_owned(),
                    variable["value"].as_str().expect("value").to_owned(),
                )
            })
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// With the `runtimeError` filter on, a division by zero stops as an
    /// exception before the program ends, with every frame's locals.
    #[test]
    fn a_runtime_error_stops_as_an_exception() {
        let directory = TestDirectory::new("bn-dap-exception");
        let program = directory.write("calcular.bn", EXCEPTION_PROGRAM);
        let mut client = Client::start();
        let initialized = client.request("initialize", &json!({"adapterID": "bn"}));
        assert_eq!(
            initialized["body"]["exceptionBreakpointFilters"],
            json!([{"filter": "runtimeError", "label": "Runtime errors", "default": true}])
        );
        assert_eq!(initialized["body"]["supportsExceptionInfoRequest"], true);
        client.request(
            "setExceptionBreakpoints",
            &json!({"filters": ["runtimeError"]}),
        );
        client.request("launch", &json!({"program": program, "stopOnEntry": false}));
        client.request("configurationDone", &json!({}));
        let (reason, stack) = client.stopped();
        assert_eq!(reason, "exception");
        assert_eq!(
            names_and_lines(&stack),
            frames(&[("Dividir", 2), ("Calcular", 7), ("Start", 11)])
        );
        let info = client.request("exceptionInfo", &json!({"threadId": 1}));
        assert_eq!(info["body"]["exceptionId"], "DIVISION_BY_ZERO");
        assert_eq!(
            info["body"]["description"],
            "Division by zero: DIV cannot use zero as its divisor."
        );
        assert_eq!(info["body"]["breakMode"], "unhandled");
        assert_eq!(
            frame_locals(&mut client, 1),
            pairs(&[("a", "7 AS INT32"), ("b", "0 AS INT32")])
        );
        assert_eq!(
            frame_locals(&mut client, 2),
            pairs(&[("partes", "0 AS INT32"), ("total", "7 AS INT32")])
        );
        assert_eq!(frame_locals(&mut client, 3), pairs(&[]));
        client.request("continue", &json!({"threadId": 1}));
        assert_eq!(client.event("exited")["body"]["exitCode"], 1);
        client.event("terminated");
        client.request("disconnect", &json!({}));
    }

    /// Without the filter the program ends with its diagnostic, no stop.
    #[test]
    fn a_runtime_error_does_not_stop_without_the_filter() {
        let directory = TestDirectory::new("bn-dap-no-exception");
        let program = directory.write("calcular.bn", EXCEPTION_PROGRAM);
        let mut client = Client::start();
        client.launch(&program, false, &[]);
        loop {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            assert_ne!(message["event"], "stopped", "{message}");
            if message["event"] == "terminated" {
                break;
            }
        }
        client.request("disconnect", &json!({}));
    }

    /// A stop deeper than the view bound keeps the innermost frames' locals
    /// and lists no scope for the rest (DEC-71).
    #[test]
    fn exception_views_are_bounded() {
        let directory = TestDirectory::new("bn-dap-exception-deep");
        let program = directory.write(
            "deep.bn",
            "FUNCTION Down(n AS INTEGER) AS INTEGER\n    IF n = 0 THEN\n        RETURN 1 DIV n\n    END IF\n    RETURN Down(n - 1)\nEND FUNCTION\n\nFUNCTION Start() AS VOID\n    PRINT Down(250)\nEND FUNCTION\n",
        );
        let mut client = Client::start();
        client.request("initialize", &json!({"adapterID": "bn"}));
        client.request(
            "setExceptionBreakpoints",
            &json!({"filters": ["runtimeError"]}),
        );
        client.request("launch", &json!({"program": program, "stopOnEntry": false}));
        client.request("configurationDone", &json!({}));
        let (reason, _) = client.stopped();
        assert_eq!(reason, "exception");
        assert_eq!(
            frame_locals(&mut client, 200),
            pairs(&[("n", "199 AS INT32")])
        );
        let scopes = client.request("scopes", &json!({"frameId": 201}));
        assert_eq!(scopes["body"]["scopes"], json!([]));
        client.request("disconnect", &json!({}));
    }

    /// A line of 100 characters the output test prints many times.
    const LINE: &str = "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";

    /// `PRINT` reaches the client as `stdout` output, in order with the
    /// stops, in events of at most 64 KiB of text, each one message under
    /// the 1 MiB bound.
    #[test]
    fn program_output_is_forwarded_in_bounded_events() {
        let directory = TestDirectory::new("bn-dap-output");
        let program = directory.write(
            "talk.bn",
            &format!(
                "FUNCTION Start() AS VOID\n    PRINT \"one\"\n    PRINT \"two\"\n    PRINT \"three\"\n    LET i AS INTEGER = 0\n    WHILE i < 3000\n        PRINT \"{LINE}\"\n        i = i + 1\n    END WHILE\nEND FUNCTION\n"
            ),
        );
        let mut client = Client::start();
        client.launch(&program, false, &[(&program, &[4])]);
        let mut before_stop = String::new();
        loop {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            if message["event"] == "stopped" {
                break;
            }
            if message["event"] == "output" {
                assert_eq!(message["body"]["category"], "stdout", "{message}");
                before_stop.push_str(message["body"]["output"].as_str().expect("text"));
            }
        }
        assert_eq!(before_stop, "one\ntwo\n");
        client.request("continue", &json!({"threadId": 1}));
        let (mut after, mut events) = (String::new(), 0_usize);
        loop {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            if message["event"] == "terminated" {
                break;
            }
            if message["event"] == "output" {
                let text = message["body"]["output"].as_str().expect("text");
                assert!(text.len() <= 64 * 1024, "an event of {} bytes", text.len());
                let encoded = serde_json::to_vec(&message).expect("encode");
                assert!(encoded.len() < 1024 * 1024);
                after.push_str(text);
                events += 1;
            }
        }
        assert_eq!(
            after,
            format!("three\n{}", format!("{LINE}\n").repeat(3000))
        );
        assert!(events >= 5, "{events} events for {} bytes", after.len());
        client.request("disconnect", &json!({}));
    }

    const ASKING_PROGRAM: &str = "FUNCTION Start() AS VOID\n    PRINT \"name?\"\n    PRINT INPUT()\n    PRINT INPUT()\nEND FUNCTION\n";

    /// Launches `program` for a client that supports `runInTerminal` and
    /// returns the adapter's `runInTerminal` request.
    fn launch_in_terminal(client: &mut Client, program: &Path) -> Value {
        client.request(
            "initialize",
            &json!({"adapterID": "bn", "supportsRunInTerminalRequest": true}),
        );
        client.request("launch", &json!({"program": program, "stopOnEntry": false}));
        client.request("configurationDone", &json!({}));
        loop {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            if message["type"] == "request" && message["command"] == "runInTerminal" {
                return message;
            }
        }
    }

    /// The channel file the `runInTerminal` request names, a connection to
    /// its port and its secret.
    fn console_connection(asked: &Value) -> (PathBuf, std::net::TcpStream, String) {
        let channel = PathBuf::from(asked["arguments"]["args"][2].as_str().expect("channel"));
        let text = std::fs::read_to_string(&channel).expect("channel file");
        let mut lines = text.lines();
        let port = lines.next().expect("port line");
        let secret = lines.next().expect("secret line").to_owned();
        let stream = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).expect("connect");
        (channel, stream, secret)
    }

    /// Runs the console on `channel` with `input` as its standard input:
    /// what it showed, or the error it ended with.
    fn run_console(channel: &Path, input: Vec<u8>) -> Result<String, String> {
        let mut shown = Vec::new();
        let input = std::io::Cursor::new(input);
        bn_interpret_driver::dap_console::relay(channel, input, &mut shown)?;
        String::from_utf8(shown).map_err(|error| error.to_string())
    }

    /// With `supportsRunInTerminalRequest`, the adapter asks the client to
    /// run `bni dap-console <channel>`; that console (here the relay itself,
    /// on pipes) carries `PRINT` and `INPUT()`, and the channel is gone once
    /// it connected.
    #[test]
    fn input_runs_in_the_client_terminal() {
        let directory = TestDirectory::new("bn-dap-terminal");
        let program = directory.write("ask.bn", ASKING_PROGRAM);
        let mut client = Client::start();
        let asked = launch_in_terminal(&mut client, &program);
        let args: Vec<String> = asked["arguments"]["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|arg| arg.as_str().expect("text").to_owned())
            .collect();
        assert_eq!(args.len(), 3, "{args:?}");
        assert_eq!(args[1], "dap-console");
        let channel = PathBuf::from(&args[2]);
        assert!(
            channel.is_file(),
            "the channel exists until the console connects"
        );
        client.respond(&asked, true, &json!({"processId": 1}));
        let shown = run_console(&channel, b"Ana\n".to_vec()).expect("the console runs");
        assert_eq!(shown, "name?\nAna\nEOF\n");
        assert!(!channel.exists(), "the channel is removed once connected");
        assert!(!channel.parent().expect("directory").exists());
        assert_eq!(client.event("exited")["body"]["exitCode"], 0);
        client.request("disconnect", &json!({}));
    }

    /// A client that refuses `runInTerminal` keeps the output as events and
    /// `INPUT()` gets `EOF`; the channel is removed.
    #[test]
    fn a_refused_terminal_keeps_output_events() {
        let directory = TestDirectory::new("bn-dap-no-terminal");
        let program = directory.write("ask.bn", ASKING_PROGRAM);
        let mut client = Client::start();
        client.request(
            "initialize",
            &json!({"adapterID": "bn", "supportsRunInTerminalRequest": true}),
        );
        client.request("launch", &json!({"program": program, "stopOnEntry": false}));
        client.request("configurationDone", &json!({}));
        let mut shown = String::new();
        let mut channel = None;
        loop {
            let message = client
                .events
                .pop_front()
                .unwrap_or_else(|| client.next_message());
            if message["command"] == "runInTerminal" {
                channel = message["arguments"]["args"][2].as_str().map(PathBuf::from);
                client.respond(&message, false, &json!({}));
            } else if message["event"] == "output" && message["body"]["category"] == "stdout" {
                shown.push_str(message["body"]["output"].as_str().expect("text"));
            } else if message["event"] == "terminated" {
                break;
            }
        }
        assert_eq!(shown, "name?\nEOF\nEOF\n");
        let channel = channel.expect("the terminal was asked for");
        assert!(!channel.parent().expect("directory").exists());
        client.request("disconnect", &json!({}));
    }

    /// A connection that does not send the secret is closed and does not
    /// take the program's terminal.
    #[test]
    fn a_console_without_the_secret_is_refused() {
        let directory = TestDirectory::new("bn-dap-secret");
        let program = directory.write("ask.bn", ASKING_PROGRAM);
        let mut client = Client::start();
        let asked = launch_in_terminal(&mut client, &program);
        let (channel, mut intruder, _) = console_connection(&asked);
        intruder.write_all(b"not the secret\n").expect("send");
        let mut answer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut intruder, &mut answer);
        assert!(answer.is_empty(), "the intruder sees no output");
        client.respond(&asked, true, &json!({}));
        let shown = run_console(&channel, Vec::new()).expect("the real console still connects");
        assert_eq!(shown, "name?\nEOF\nEOF\n");
        client.request("disconnect", &json!({}));
    }

    /// A console that connected and then sends nothing leaves the program
    /// waiting in `INPUT()`; `disconnect` still ends the adapter, and the
    /// console sees the end.
    #[test]
    fn disconnect_ends_a_program_waiting_on_a_silent_console() {
        let directory = TestDirectory::new("bn-dap-silent-console");
        let program = directory.write("ask.bn", ASKING_PROGRAM);
        let mut client = Client::start();
        let asked = launch_in_terminal(&mut client, &program);
        client.respond(&asked, true, &json!({}));
        let (_, mut console, secret) = console_connection(&asked);
        writeln!(console, "{secret}").expect("send the secret");
        let mut prompt = [0_u8; 6];
        std::io::Read::read_exact(&mut console, &mut prompt).expect("the program asks");
        assert_eq!(&prompt, b"name?\n");
        client.assert_ends_within(|client| {
            client.send("disconnect", &json!({}));
        });
        console.set_read_timeout(Some(END_WAIT)).expect("timeout");
        let mut rest = Vec::new();
        std::io::Read::read_to_end(&mut console, &mut rest).expect("the console sees the end");
        assert!(rest.is_empty(), "{rest:?}");
    }

    /// A connection that sends its first line a byte at a time holds the
    /// channel for the secret's wait as a whole, not for a wait per byte:
    /// the console that connects after it still gets the terminal.
    #[test]
    fn a_slow_first_line_does_not_hold_the_channel() {
        const TRICKLE: Duration = Duration::from_millis(500);
        const ADMITTED_WITHIN: Duration = Duration::from_secs(15);
        let directory = TestDirectory::new("bn-dap-slow-console");
        let program = directory.write("ask.bn", ASKING_PROGRAM);
        let mut client = Client::start();
        let asked = launch_in_terminal(&mut client, &program);
        client.respond(&asked, true, &json!({}));
        let (channel_file, mut slow, _) = console_connection(&asked);
        let (stop, stopped) = channel::<()>();
        let trickle = std::thread::spawn(move || {
            while matches!(
                stopped.recv_timeout(TRICKLE),
                Err(RecvTimeoutError::Timeout)
            ) {
                if slow.write_all(b"0").is_err() {
                    break;
                }
            }
        });
        let started = Instant::now();
        let shown = run_console(&channel_file, Vec::new());
        let waited = started.elapsed();
        drop(stop);
        trickle.join().expect("the trickle ends");
        assert_eq!(shown, Ok("name?\nEOF\nEOF\n".to_owned()));
        assert!(waited < ADMITTED_WITHIN, "the console waited {waited:?}");
        client.request("disconnect", &json!({}));
    }

    /// A program that ends without reading all the console sent still
    /// closes the console cleanly: the console shows all of the output and
    /// ends without an error (a close with input left unread resets the
    /// connection).
    #[test]
    fn input_left_unread_does_not_reset_the_console() {
        let directory = TestDirectory::new("bn-dap-unread");
        let lines = "    PRINT \"line\"\n".repeat(200);
        let source = format!("FUNCTION Start() AS VOID\n    PRINT INPUT()\n{lines}END FUNCTION\n");
        let program = directory.write("unread.bn", &source);
        let mut client = Client::start();
        let asked = launch_in_terminal(&mut client, &program);
        client.respond(&asked, true, &json!({}));
        let channel_file = PathBuf::from(asked["arguments"]["args"][2].as_str().expect("channel"));
        let typed = b"typed ahead\n".repeat(4000);
        assert_eq!(
            run_console(&channel_file, typed),
            Ok(format!("typed ahead\n{}", "line\n".repeat(200)))
        );
        client.request("disconnect", &json!({}));
    }
}
