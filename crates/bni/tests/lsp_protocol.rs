#![allow(clippy::map_unwrap_or)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use std::{
    fmt::Write as _,
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

mod common;
use common::TestDirectory;

const MESSAGE_TIMEOUT: Duration = Duration::from_secs(5);

struct LspClient {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<Result<Value, String>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl LspClient {
    fn spawn() -> Self {
        let path = std::env::var_os("BN_INTERPRETER")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_bni")));
        let mut child = Command::new(path)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start bni lsp");
        let stdout = child.stdout.take().expect("LSP stdout pipe");
        let stdin = child.stdin.take().expect("LSP stdin pipe");
        let (sender, messages) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                match read_message(&mut stdout) {
                    Ok(Some(message)) => {
                        if sender.send(Ok(message)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        break;
                    }
                }
            }
        });
        Self {
            child,
            stdin: Some(stdin),
            messages,
            reader: Some(reader),
        }
    }

    fn send(&mut self, message: &Value) {
        let payload = serde_json::to_vec(&message).expect("serialize LSP message");
        let stdin = self.stdin.as_mut().expect("open LSP stdin");
        write!(stdin, "Content-Length: {}\r\n\r\n", payload.len()).expect("write LSP header");
        stdin.write_all(&payload).expect("write LSP payload");
        stdin.flush().expect("flush LSP payload");
    }

    fn receive_until(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + MESSAGE_TIMEOUT;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for matching LSP message");
            let message = self
                .messages
                .recv_timeout(remaining)
                .expect("timed out waiting for LSP output")
                .expect("read framed LSP message");
            if predicate(&message) {
                return message;
            }
        }
    }

    fn receive_id(&self, request_id: i64) -> Value {
        self.receive_until(|message| message.get("id").and_then(Value::as_i64) == Some(request_id))
    }

    fn receive_diagnostics(&self, uri: &str, code: Option<&str>) -> Value {
        self.receive_until(|message| {
            if message.get("method").and_then(Value::as_str)
                != Some("textDocument/publishDiagnostics")
            {
                return false;
            }
            let Some(params) = message.get("params") else {
                return false;
            };
            if params.get("uri").and_then(Value::as_str) != Some(uri) {
                return false;
            }
            code.is_none_or(|expected| {
                params["diagnostics"].as_array().is_some_and(|diagnostics| {
                    diagnostics
                        .iter()
                        .any(|item| item.get("code").and_then(Value::as_str) == Some(expected))
                })
            })
        })
    }

    fn shutdown(mut self, request_id: i64) {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": "shutdown",
            "params": null
        }));
        assert!(
            self.receive_id(request_id)["result"].is_null(),
            "the request answers with a null result"
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if self.child.try_wait().expect("poll LSP exit").is_some() {
                break;
            }
            if Instant::now() >= deadline {
                self.child.kill().expect("terminate LSP after exit timeout");
                self.child.wait().expect("reap terminated LSP");
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if let Some(reader) = self.reader.take() {
            reader.join().expect("join LSP reader");
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.stdin.take();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>, String> {
    let mut content_length = None;
    loop {
        let mut header = String::new();
        let bytes = reader
            .read_line(&mut header)
            .map_err(|error| error.to_string())?;
        if bytes == 0 {
            return Ok(None);
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            content_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    let length = content_length.ok_or_else(|| "LSP message lacks Content-Length".to_owned())?;
    let mut payload = vec![0; length];
    reader
        .read_exact(&mut payload)
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&payload)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn initialize(client: &mut LspClient, request_id: i64) -> Value {
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "initialize",
        "params": {"capabilities": {}}
    }));
    let initialized = client.receive_id(request_id);
    client.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
    initialized
}

/// `file:` URI for an absolute path as an editor sends it (RFC 8089): forward
/// slashes, a drive letter after `file:///` on Windows, and percent-encoding.
fn file_uri(path: &std::path::Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

#[test]
fn advertised_requests_and_full_sync_change() {
    let mut client = LspClient::spawn();
    let initialized = initialize(&mut client, 1);
    assert!(
        initialized["result"]["capabilities"]
            .get("completionProvider")
            .is_some()
    );

    // An unsaved buffer in a real directory, as an editor names it (a
    // drive-less `file:///tmp/…` is not a Windows editor URI).
    let directory = TestDirectory::new("basic next lsp");
    let uri = &file_uri(&directory.join("basic-next-lsp.bn"));
    let text = "FUNCTION Start() AS VOID\n    PRINT \"ok\"\nEND FUNCTION\n";
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": uri, "languageId": "basicnext", "version": 1, "text": text}}
    }));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/documentSymbol",
        "params": {"textDocument": {"uri": uri}}
    }));
    assert!(client.receive_id(2)["result"].is_array());
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "textDocument/completion",
        "params": {"textDocument": {"uri": uri}, "position": {"line": 1, "character": 4}}
    }));
    assert!(client.receive_id(3).get("result").is_some());
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": text.replace("ok", "changed")}]
        }
    }));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "textDocument/hover",
        "params": {"textDocument": {"uri": uri}, "position": {"line": 0, "character": 9}}
    }));
    assert!(client.receive_id(4).get("result").is_some());
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didClose",
        "params": {"textDocument": {"uri": uri}}
    }));
    let closed = client.receive_diagnostics(uri, None);
    assert_eq!(closed["params"]["diagnostics"], json!([]));

    let reopened = "FUNCTION Start() AS INTEGER\n    RETURN \"bad\"\nEND FUNCTION\n";
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": uri, "languageId": "basicnext", "version": 3, "text": reopened}}
    }));
    let diagnostics = client.receive_diagnostics(uri, Some("TYPE_MISMATCH"));
    assert!(
        diagnostics["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.get("code").and_then(Value::as_str) == Some("TYPE_MISMATCH"))
            })
    );
    client.shutdown(5);
}

#[test]
fn unsaved_import_change_republishes_dependent_diagnostics() {
    let root = TestDirectory::new("basic next lsp");
    let main_path = root.join("main.bn");
    let module_path = root.join("Module.bn");
    let main_uri = file_uri(&main_path);
    let module_uri = file_uri(&module_path);
    let main_text = "IMPORT Module AS Module\nFUNCTION Start() AS INTEGER\nRETURN Module.Value()\nEND FUNCTION\n";
    let module_text = "EXPORT FUNCTION Value() AS INTEGER\nRETURN 1\nEND FUNCTION\n";
    fs::write(&main_path, main_text).expect("write main LSP fixture");
    fs::write(&module_path, module_text).expect("write module LSP fixture");

    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    for (uri, text) in [(&main_uri, main_text), (&module_uri, module_text)] {
        client.send(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "basicnext", "version": 1, "text": text}}
        }));
    }
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": {"uri": module_uri, "version": 2},
            "contentChanges": [{"text": module_text.replace("RETURN 1", "RETURN \"bad\"")}]
        }
    }));
    let diagnostics = client.receive_diagnostics(&module_uri, Some("TYPE_MISMATCH"));
    let first = &diagnostics["params"]["diagnostics"][0];
    assert_eq!(first["code"], "TYPE_MISMATCH");
    assert_eq!(first["range"]["start"]["line"], 1);
    client.shutdown(2);
}

/// An import that is not open in the editor is read from disk, so the server
/// must decode the entry URI (`%20`, and `/C:` on Windows) into a real path.
#[test]
fn closed_import_resolves_from_disk_under_an_encoded_path() {
    let root = TestDirectory::new("basic next lsp");
    let main_path = root.join("main.bn");
    let main_uri = file_uri(&main_path);
    assert!(main_uri.contains("%20"), "{main_uri}");
    let main_text = "IMPORT Module AS Module\nFUNCTION Start() AS INTEGER\nRETURN Module.Value()\nEND FUNCTION\n";
    fs::write(&main_path, main_text).expect("write main LSP fixture");
    fs::write(
        root.join("Module.bn"),
        "EXPORT FUNCTION Value() AS INTEGER\nRETURN 1\nEND FUNCTION\n",
    )
    .expect("write module LSP fixture");

    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": main_uri, "languageId": "basicnext", "version": 1, "text": main_text}}
    }));
    let published = client.receive_diagnostics(&main_uri, None);
    assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");
    client.shutdown(2);
}

/// Hostile buffers are diagnostics, never the end of the server: an
/// incomplete buffer answers `documentSymbol` with no symbols, and 20 000
/// nested parentheses publish `NESTING_TOO_DEEP`; the server still answers.
#[test]
fn hostile_buffers_keep_the_server_up() {
    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    let directory = TestDirectory::new("basic next lsp");
    let uri = &file_uri(&directory.join("typing.bn"));
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": uri, "languageId": "basicnext", "version": 1, "text": "FUNCTION Start("}}
    }));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/documentSymbol",
        "params": {"textDocument": {"uri": uri}}
    }));
    assert_eq!(client.receive_id(2)["result"], json!([]));

    let deep = format!(
        "FUNCTION Start() AS INTEGER\n    PRINT {}1{}\n    RETURN 0\nEND FUNCTION\n",
        "(".repeat(20_000),
        ")".repeat(20_000)
    );
    client.send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": deep}]
        }
    }));
    client.receive_diagnostics(uri, Some("NESTING_TOO_DEEP"));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "textDocument/documentSymbol",
        "params": {"textDocument": {"uri": uri}}
    }));
    assert!(client.receive_id(3)["result"].is_array());
    client.shutdown(4);
}

impl LspClient {
    /// Sends `exit` and returns the server's exit status (`None` when it is
    /// still running after the deadline, which kills it).
    fn exit_status(mut self) -> Option<i32> {
        self.send(&json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(status) = self.child.try_wait().expect("poll LSP exit") {
                return status.code();
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_running(&mut self) {
        assert!(
            self.child.try_wait().expect("poll LSP process").is_none(),
            "the LSP server is still running"
        );
    }
}

/// The request methods the server advertises in its capabilities.
const ADVERTISED_REQUESTS: [&str; 6] = [
    "textDocument/completion",
    "textDocument/definition",
    "textDocument/references",
    "textDocument/hover",
    "textDocument/documentSymbol",
    "textDocument/foldingRange",
];

#[test]
fn initialize_result_holds_the_capabilities() {
    let mut client = LspClient::spawn();
    let initialized = initialize(&mut client, 1);
    let result = initialized["result"]
        .as_object()
        .expect("initialize answers with an InitializeResult object");
    for key in result.keys() {
        assert!(
            key == "capabilities" || key == "serverInfo",
            "unexpected member {key} beside the capabilities: {initialized}"
        );
    }
    let capabilities = &result["capabilities"];
    for provider in [
        "completionProvider",
        "definitionProvider",
        "referencesProvider",
        "hoverProvider",
        "documentSymbolProvider",
        "foldingRangeProvider",
        "textDocumentSync",
    ] {
        assert!(
            capabilities.get(provider).is_some(),
            "{provider} is not under result.capabilities: {initialized}"
        );
    }
    client.shutdown(2);
}

#[test]
fn invalid_params_answer_the_request_and_keep_the_session() {
    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    // Malformed notifications are dropped; they do not end the session.
    for method in [
        "textDocument/didOpen",
        "textDocument/didChange",
        "textDocument/didClose",
    ] {
        client.send(&json!({"jsonrpc": "2.0", "method": method, "params": {}}));
    }
    let mut id = 10;
    for method in ADVERTISED_REQUESTS {
        client.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {}}));
        let answer = client.receive_id(id);
        assert_eq!(
            answer["error"]["code"],
            json!(-32602),
            "{method} with invalid params answers InvalidParams: {answer}"
        );
        id += 1;
    }
    let directory = TestDirectory::new("basic next lsp");
    let uri = &file_uri(&directory.join("after-invalid.bn"));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/foldingRange",
        "params": {"textDocument": {"uri": uri}}
    }));
    assert!(
        client.receive_id(id)["result"].is_array(),
        "a valid request after the invalid ones is answered"
    );
    client.assert_running();
    client.shutdown(id + 1);
}

#[test]
fn requests_after_shutdown_are_rejected() {
    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    client.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}));
    assert!(client.receive_id(2)["result"].is_null());
    let directory = TestDirectory::new("basic next lsp");
    let uri = &file_uri(&directory.join("after-shutdown.bn"));
    client.send(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "textDocument/foldingRange",
        "params": {"textDocument": {"uri": uri}}
    }));
    let answer = client.receive_id(3);
    assert_eq!(
        answer["error"]["code"],
        json!(-32600),
        "a request after shutdown answers InvalidRequest: {answer}"
    );
    client.send(&json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null}));
    assert_eq!(client.receive_id(4)["error"]["code"], json!(-32600));
    assert_eq!(
        client.exit_status(),
        Some(0),
        "exit after shutdown ends with 0"
    );
}

#[test]
fn exit_without_shutdown_ends_with_status_1() {
    let mut client = LspClient::spawn();
    initialize(&mut client, 1);
    assert_eq!(
        client.exit_status(),
        Some(1),
        "exit without shutdown ends with 1"
    );
}
