// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Persistent interactive session NDJSON protocol server (bni eval --session).
//! Handles multi-turn incremental interpretation, submission classification,
//! and compiler/ARC introspection queries over stdio.

use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    process::ExitCode,
    time::Duration,
};

use bn_cli::{diagnostics::diagnostic_json, options::Options, output::tool_error};
use bn_frontend::{
    SessionAccumulator, SubmissionKind,
    session::{ClassifiedTokenKind, SubmissionCompleteness, classify_submission},
    token::reserved_words,
};
use bn_interp::InteractiveSession;
use bn_ir::SymbolId;
use bn_source::SourceFile;
use bn_value::Value;
use serde_json::{Value as JsonValue, json};

use crate::interactive::{InteractiveCoordinator, TurnOutcome};

/// Summary statistics over a slice of benchmark durations.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DurationSummary {
    pub total: Duration,
    pub min: Duration,
    pub median: Duration,
    pub mean: Duration,
}

/// Sorts `samples` in place and returns its total, minimum, median, and mean.
/// An empty slice yields all zeroes. For even-length slices, `median` is the
/// upper-middle element (`samples[samples.len() / 2]`). Accumulation saturates
/// at [`Duration::MAX`] rather than overflowing.
#[must_use]
pub fn summarize_durations(samples: &mut [Duration]) -> DurationSummary {
    if samples.is_empty() {
        return DurationSummary::default();
    }
    samples.sort_unstable();
    let total = samples
        .iter()
        .copied()
        .fold(Duration::ZERO, Duration::saturating_add);
    let min = samples[0];
    let median = samples[samples.len() / 2];
    let count = u32::try_from(samples.len()).unwrap_or(u32::MAX);
    let mean = total.checked_div(count).unwrap_or(Duration::ZERO);
    DurationSummary {
        total,
        min,
        median,
        mean,
    }
}

fn classified_kind_str(kind: ClassifiedTokenKind) -> &'static str {
    match kind {
        ClassifiedTokenKind::Keyword => "keyword",
        ClassifiedTokenKind::Identifier => "identifier",
        ClassifiedTokenKind::Number => "number",
        ClassifiedTokenKind::String => "string",
        ClassifiedTokenKind::Comment => "comment",
        ClassifiedTokenKind::Symbol => "symbol",
        ClassifiedTokenKind::Operator => "operator",
        ClassifiedTokenKind::Special => "special",
        ClassifiedTokenKind::Newline => "newline",
        ClassifiedTokenKind::Whitespace => "whitespace",
        ClassifiedTokenKind::Other => "other",
    }
}

fn value_to_summary_json(val: &Value) -> JsonValue {
    match val {
        Value::Integer(i, _) => json!(i),
        Value::Float(f, _) => json!(f),
        Value::Boolean(b) => json!(b),
        Value::String(s) => json!(s.as_ref()),
        Value::Vector(v) => {
            json!({
                "kind": "vector",
                "length": v.len(),
                "elements": v.iter().take(10).map(value_to_summary_json).collect::<Vec<_>>()
            })
        }
        Value::Record { record } => {
            json!({
                "kind": "struct",
                "type_name": record.type_name().as_ref(),
                "length": record.len(),
                "fields": record.iter().take(10).map(value_to_summary_json).collect::<Vec<_>>()
            })
        }
        Value::LibraryHandle { class, id } => json!({
            "kind": "handle",
            "provider": class.provider.as_ref(),
            "class": class.kind.as_ref(),
            "id": id,
        }),
        Value::Object { class, handle } => json!({
            "kind": "object",
            "class": class.as_ref(),
            "slot": handle.slot
        }),
        Value::Pointer { handle, element } => json!({
            "kind": "pointer",
            "slot": handle.slot,
            "element": element
        }),
        Value::Null => json!(null),
        Value::Date(d) => json!({"kind": "date", "days": d}),
        Value::Time(t) => json!({"kind": "time", "micros": t}),
        Value::TimeZone(tz) => json!({"kind": "timezone", "zone": tz.as_ref()}),
        _ => json!(format!("{val:?}")),
    }
}

fn handle_classify(req: &JsonValue, options: &Options) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    match classify_submission(source) {
        SubmissionCompleteness::Complete { tokens } => {
            let tokens_json = tokens
                .into_iter()
                .map(|t| {
                    json!({
                        "kind": classified_kind_str(t.kind),
                        "text": t.text,
                        "offset": t.offset,
                        "length": t.length,
                        "line": t.line,
                        "column": t.column,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "ok": true,
                "status": "complete",
                "tokens": tokens_json,
            })
        }
        SubmissionCompleteness::Incomplete {
            tokens,
            open_constructs,
        } => {
            let tokens_json = tokens
                .into_iter()
                .map(|t| {
                    json!({
                        "kind": classified_kind_str(t.kind),
                        "text": t.text,
                        "offset": t.offset,
                        "length": t.length,
                        "line": t.line,
                        "column": t.column,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "ok": true,
                "status": "incomplete",
                "tokens": tokens_json,
                "open_constructs": open_constructs,
            })
        }
        SubmissionCompleteness::Invalid { tokens, diagnostic } => {
            let source_file = SourceFile::new("<session-classify>", source);
            let tokens_json = tokens
                .into_iter()
                .map(|t| {
                    json!({
                        "kind": classified_kind_str(t.kind),
                        "text": t.text,
                        "offset": t.offset,
                        "length": t.length,
                        "line": t.line,
                        "column": t.column,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "ok": false,
                "status": "invalid",
                "tokens": tokens_json,
                "diagnostics": [diagnostic_json(&diagnostic, &source_file, options, "syntax", None)],
            })
        }
    }
}

fn handle_submit(
    req: &JsonValue,
    options: &Options,
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
    client: ClientInput<'_, impl BufRead, impl Write>,
) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    // The turn's `EPRINT` text is its answer's "stderr" (ide-tooling.md,
    // "Interactive sessions").
    let errors = TurnErrors::default();
    let previous =
        session.replace_error_stream(bn_interp::error_stream::ErrorStream::new(errors.clone()));
    let source_file = SourceFile::new("<session>", source);
    session.show_run_diagnostics(crate::run::run_diagnostics(
        source_file.clone(),
        None,
        options.clone(),
    ));
    let outcome = InteractiveCoordinator::execute_turn_with_io(
        accumulator,
        session,
        source,
        client,
        io::sink(),
    );
    session.replace_error_stream(previous);
    let stderr = errors.text();

    match outcome {
        TurnOutcome::CompilationFailure(diag) => {
            json!({
                "ok": false,
                "exit_code": 1,
                "stdout": "",
                "stderr": "",
                "result_value": null,
                "result_type": null,
                "structured_data": null,
                "diagnostics": [diagnostic_json(&diag, &source_file, options, "semantic", None)],
            })
        }
        TurnOutcome::RuntimeFailure { stdout, diagnostic } => {
            json!({
                "ok": false,
                "exit_code": 1,
                "stdout": stdout,
                "stderr": stderr,
                "result_value": null,
                "result_type": null,
                "structured_data": null,
                "diagnostics": [diagnostic_json(&diagnostic, &source_file, options, "runtime", None)],
            })
        }
        TurnOutcome::Success(res) => {
            let structured_data = res
                .returned_value
                .as_ref()
                .map(value_to_summary_json)
                .or_else(|| {
                    if res.updated_variables.len() == 1 {
                        res.updated_variables
                            .values()
                            .next()
                            .map(value_to_summary_json)
                    } else {
                        None
                    }
                });

            json!({
                "ok": true,
                "exit_code": res.exit_code,
                "stdout": res.stdout,
                "stderr": stderr + &released_notices(&res.released),
                "result_value": res.result_value,
                "result_type": res.result_type,
                "structured_data": structured_data,
                "diagnostics": [],
            })
        }
    }
}

fn handle_type(
    req: &JsonValue,
    options: &Options,
    accumulator: &mut SessionAccumulator,
) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    match accumulator.compile_submission(source) {
        Ok(prepared_sub) => {
            let ty_name = if prepared_sub.kind == SubmissionKind::Expression {
                prepared_sub
                    .prepared
                    .models
                    .first()
                    .and_then(|m| {
                        m.expressions
                            .last()
                            .map(|e| bn_frontend::semantic::display(&e.ty))
                    })
                    .unwrap_or_else(|| "VOID".to_string())
            } else {
                "VOID".to_string()
            };
            json!({
                "ok": true,
                "type": ty_name,
            })
        }
        Err(diag) => {
            let source_file = SourceFile::new("<session-type>", source);
            json!({
                "ok": false,
                "diagnostics": [diagnostic_json(&diag, &source_file, options, "semantic", None)],
            })
        }
    }
}

fn handle_bindings(accumulator: &SessionAccumulator, session: &InteractiveSession) -> JsonValue {
    let mut variables = Vec::new();
    for (name, ty) in accumulator.variables() {
        let val_str = session
            .variables()
            .get(name)
            .map(|v| format!("{v:?}"))
            .unwrap_or_default();
        variables.push(json!({
            "name": name,
            "type": ty,
            "value": val_str,
        }));
    }
    json!({
        "ok": true,
        "variables": variables,
        "constants": accumulator.constants(),
        "declarations": accumulator.declarations(),
        "imports": accumulator.imports(),
    })
}

fn handle_policy(options: &Options, interpreter: &crate::options::InterpreterOptions) -> JsonValue {
    json!({
        "ok": true,
        "policy": {
            "sandbox": options.sandbox,
            "no_filesystem": !interpreter.filesystem,
            "read_roots": options.read_roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "write_roots": options.write_roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "module_paths": options.module_paths.iter().map(|m| m.path.display().to_string()).collect::<Vec<_>>(),
            "ffi_paths": interpreter.ffi_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }
    })
}

fn handle_reset(
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
) -> JsonValue {
    accumulator.reset();
    session.reset();
    json!({"ok": true})
}

fn handle_ir(req: &JsonValue, accumulator: &mut SessionAccumulator) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    let ir_str = if source.trim().is_empty() {
        let exported = accumulator.export_program();
        match accumulator.compile_submission(&exported) {
            Ok(sub) => format!("{:?}", sub.prepared.validated),
            Err(_) => String::new(),
        }
    } else {
        match accumulator.compile_submission(source) {
            Ok(sub) => format!("{:?}", sub.prepared.validated),
            Err(_) => String::new(),
        }
    };
    json!({
        "ok": true,
        "ir": ir_str,
    })
}

fn handle_cfg(req: &JsonValue, accumulator: &mut SessionAccumulator) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    let compiled = if source.trim().is_empty() {
        let exported = accumulator.export_program();
        accumulator.compile_submission(&exported).ok()
    } else {
        accumulator.compile_submission(source).ok()
    };

    let mut blocks_json = Vec::new();
    if let Some(sub) = compiled {
        let module = sub.prepared.validated.as_module();
        if let Some(entry) = module.entry() {
            for block in &entry.blocks {
                let instrs: Vec<String> = block
                    .instructions
                    .iter()
                    .map(|i| format!("{i:?}"))
                    .collect();
                blocks_json.push(json!({
                    "id": block.id.0,
                    "instructions": instrs,
                    "terminator": format!("{:?}", block.terminator),
                }));
            }
        }
    }
    json!({
        "ok": true,
        "blocks": blocks_json,
    })
}

fn handle_arc(session: &InteractiveSession) -> JsonValue {
    let inspection = session.arc_inspection();
    let objects_json: Vec<JsonValue> = inspection
        .live_objects
        .iter()
        .map(|obj| {
            json!({
                "id": obj.id.bits(),
                "class": &obj.class,
                "strong": obj.strong,
                "status": if obj.strong > 0 { "ALIVE" } else { "RELEASED" },
            })
        })
        .collect();

    json!({
        "ok": true,
        "total_live_objects": inspection.total_live_objects,
        "live_memory_allocations": inspection.live_memory_allocations,
        "live_instances": inspection.live_instances,
        "objects": objects_json,
    })
}

fn handle_bench(
    req: &JsonValue,
    options: &Options,
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
) -> JsonValue {
    let source = req["source"].as_str().unwrap_or("");
    let iterations = req["iterations"].as_u64().unwrap_or(100).clamp(1, 10_000) as usize;
    let prepared_sub = match accumulator.compile_submission(source) {
        Ok(sub) => sub,
        Err(diag) => {
            let source_file = SourceFile::new("<session-bench>", source);
            return json!({
                "ok": false,
                "diagnostics": [diagnostic_json(&diag, &source_file, options, "semantic", None)],
            });
        }
    };

    let mut var_symbol_map = HashMap::new();
    if let Some(model) = prepared_sub.prepared.root_model() {
        for sym in &model.symbols {
            var_symbol_map.insert(sym.name.clone(), SymbolId::from_raw(sym.id.value()));
        }
    }

    let initial_arc = session.arc_inspection();
    let mut times = Vec::with_capacity(iterations);

    for _ in 0..iterations {
        let input = io::empty();
        let mut output = io::sink();
        let start = std::time::Instant::now();
        let _ = session.execute_submission(
            &prepared_sub.prepared.validated,
            &var_symbol_map,
            &mut io::BufReader::new(input),
            &mut output,
        );
        times.push(start.elapsed());
    }

    let final_arc = session.arc_inspection();
    let summary = summarize_durations(&mut times);

    json!({
        "ok": true,
        "iterations": iterations,
        "min_ns": summary.min.as_nanos(),
        "median_ns": summary.median.as_nanos(),
        "mean_ns": summary.mean.as_nanos(),
        "total_ns": summary.total.as_nanos(),
        "arc_allocations_delta": final_arc.live_memory_allocations.saturating_sub(initial_arc.live_memory_allocations),
        "live_objects_delta": final_arc.total_live_objects.saturating_sub(initial_arc.total_live_objects),
    })
}

fn handle_complete(
    req: &JsonValue,
    options: &Options,
    accumulator: &SessionAccumulator,
) -> JsonValue {
    let prefix = req["prefix"].as_str().unwrap_or("");
    let mut candidates = Vec::new();

    for kw in reserved_words() {
        if kw.starts_with(prefix) {
            candidates.push(json!({
                "name": kw,
                "kind": "keyword",
                "signature": kw,
            }));
        }
    }

    for (name, ty) in accumulator.variables() {
        if name.starts_with(prefix) {
            candidates.push(json!({
                "name": name,
                "kind": "variable",
                "signature": format!("{name} AS {ty}"),
            }));
        }
    }

    for root in &options.module_paths {
        if let Ok(entries) = std::fs::read_dir(&root.path) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("bn")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && stem.starts_with(prefix)
                {
                    candidates.push(json!({
                        "name": stem,
                        "kind": "module",
                        "signature": stem,
                    }));
                }
            }
        }
    }

    json!({
        "ok": true,
        "candidates": candidates,
    })
}

fn handle_doc(req: &JsonValue, options: &Options) -> JsonValue {
    let symbol = req["symbol"].as_str().unwrap_or("");
    let mapped = if symbol.ends_with(".Fs") {
        symbol.replace(".Fs", ".FileSystem")
    } else if symbol == "Fs" {
        symbol.replace("Fs", "FileSystem")
    } else {
        symbol.to_string()
    };

    let mut methods = bn_frontend::host_member_names(&mapped);

    if methods.is_empty() {
        let module_filename = format!("{symbol}.bn");
        for root in &options.module_paths {
            let path = root.path.join(&module_filename);
            if path.is_file() {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for line in content.lines() {
                        let trimmed = line.trim();
                        if trimmed.starts_with("EXPORT ") || trimmed.starts_with("PUBLIC ") {
                            methods.push(trimmed.to_string());
                        }
                    }
                }
                break;
            }
        }
    }

    json!({
        "ok": true,
        "symbol": symbol,
        "methods": methods,
    })
}

fn handle_export(accumulator: &SessionAccumulator) -> JsonValue {
    json!({
        "ok": true,
        "source": accumulator.export_program(),
    })
}

/// Serves the session protocol on the process's standard input and output.
#[must_use]
pub(crate) fn run_session_server(
    options: &Options,
    interpreter: &crate::options::InterpreterOptions,
) -> ExitCode {
    serve(
        options,
        interpreter,
        io::stdin().lock(),
        &mut bn_cli::output::RequestedOutput,
    )
}

/// Serves the session protocol: one JSON request per line of `input`, one
/// JSON response per line of `output`, flushed before the next request is
/// read (the client waits for each answer). Ends at end of input, at a
/// `quit` request, or with a tool error when `output` can no longer be
/// written (the client is gone).
pub(crate) fn serve(
    options: &Options,
    interpreter: &crate::options::InterpreterOptions,
    input: impl BufRead,
    output: &mut impl Write,
) -> ExitCode {
    let host = match crate::environment::host_env(options, interpreter, Vec::new()) {
        Ok(host) => host,
        Err(message) => {
            let config_invalid = bn_diag::DiagId::CONFIG_INVALID.code();
            let error_json = json!({
                "schema_version": 1,
                "ok": false,
                "exit_code": 2,
                "diagnostics": [{
                    "code": config_invalid,
                    "severity": "error",
                    "phase": "config",
                    "message": message,
                }],
            });
            let _ = respond(output, &error_json);
            return tool_error();
        }
    };

    let mut session = InteractiveSession::new(host);
    let mut accumulator = SessionAccumulator::new();
    accumulator.set_module_roots(options.module_paths.clone());

    let mut input = input;
    loop {
        let line = match read_request_line(&mut input) {
            RequestLine::Text(line) => line,
            RequestLine::End => break,
            RequestLine::TooLong => {
                // The rest of the line is never read: resynchronizing would
                // wait on a client that may send no newline at all.
                let _ = respond(output, &request_too_long());
                return tool_error();
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let resp = match serde_json::from_str::<JsonValue>(trimmed) {
            Err(_) => protocol_error("msg.session_invalid_json"),
            Ok(req) => match req["action"].as_str() {
                None => protocol_error("msg.session_action_missing"),
                Some("quit") => {
                    return if respond(output, &json!({"ok": true})).is_ok() {
                        ExitCode::SUCCESS
                    } else {
                        tool_error()
                    };
                }
                Some("submit") => handle_submit(
                    &req,
                    options,
                    &mut accumulator,
                    &mut session,
                    ClientInput::new(&mut input, output),
                ),
                Some(action) => dispatch(
                    action,
                    &req,
                    options,
                    interpreter,
                    &mut accumulator,
                    &mut session,
                ),
            },
        };
        if respond(output, &resp).is_err() {
            return tool_error();
        }
    }

    ExitCode::SUCCESS
}

/// The response to one request whose `action` is not `quit`.
fn dispatch(
    action: &str,
    req: &JsonValue,
    options: &Options,
    interpreter: &crate::options::InterpreterOptions,
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
) -> JsonValue {
    match action {
        "classify" => handle_classify(req, options),
        "type" => handle_type(req, options, accumulator),
        "bindings" => handle_bindings(accumulator, session),
        "policy" => handle_policy(options, interpreter),
        "reset" => handle_reset(accumulator, session),
        "ir" => handle_ir(req, accumulator),
        "cfg" => handle_cfg(req, accumulator),
        "arc" => handle_arc(session),
        "bench" => handle_bench(req, options, accumulator, session),
        "complete" => handle_complete(req, options, accumulator),
        "doc" => handle_doc(req, options),
        "export" => handle_export(accumulator),
        _ => protocol_error("msg.session_unknown_action"),
    }
}

/// One request line as the server reads it.
enum RequestLine {
    /// The line, without its line ending.
    Text(String),
    /// End of input, a read failure or a line that is not UTF-8: the
    /// session ends.
    End,
    /// A line longer than `REQUEST_LINE_BYTES`; only the cap and one byte
    /// were buffered.
    TooLong,
}

/// Reads one request line, buffering at most one byte past
/// `REQUEST_LINE_BYTES`: a client that never sends a newline
/// cannot grow the server's memory.
fn read_request_line(input: &mut impl BufRead) -> RequestLine {
    let cap = bn_limits::session::REQUEST_LINE_BYTES;
    let bound = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    match io::Read::take(&mut *input, bound).read_until(b'\n', &mut bytes) {
        Ok(0) | Err(_) => return RequestLine::End,
        Ok(_) => {}
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    } else if bytes.len() > cap {
        return RequestLine::TooLong;
    }
    String::from_utf8(bytes).map_or(RequestLine::End, RequestLine::Text)
}

/// The standard input of a `submit` turn (ide-tooling.md, "`INPUT` in a
/// session"): the process's standard input carries the requests, so a read
/// the pending line cannot serve asks the client with an `input_request`
/// event and takes the text of its `input` request. Once one read gets end
/// of file, the rest of the turn does too, without asking.
struct ClientInput<'a, I: BufRead, O: Write> {
    requests: &'a mut I,
    answers: &'a mut O,
    /// The answered line and its line ending, not yet read by the turn.
    pending: Vec<u8>,
    /// Bytes of `pending` the turn has read.
    taken: usize,
    /// End of file was given; later reads give it again.
    ended: bool,
}

impl<'a, I: BufRead, O: Write> ClientInput<'a, I, O> {
    fn new(requests: &'a mut I, answers: &'a mut O) -> Self {
        Self {
            requests,
            answers,
            pending: Vec::new(),
            taken: 0,
            ended: false,
        }
    }

    /// Asks the client for one line: the text and its line ending, or
    /// `None` for end of file.
    fn ask(&mut self) -> Option<Vec<u8>> {
        respond(self.answers, &json!({"event": "input_request"})).ok()?;
        let RequestLine::Text(line) = read_request_line(self.requests) else {
            return None;
        };
        let Ok(request) = serde_json::from_str::<JsonValue>(line.trim()) else {
            let _ = respond(self.answers, &protocol_error("msg.session_invalid_json"));
            return None;
        };
        if request["action"].as_str() != Some("input") {
            // Not run in the middle of a turn: answered, and INPUT ends.
            let _ = respond(self.answers, &protocol_error("msg.session_input_expected"));
            return None;
        }
        let text = request["text"].as_str()?;
        if text.contains(['\n', '\r']) {
            return None;
        }
        let mut answer = text.as_bytes().to_vec();
        answer.push(b'\n');
        Some(answer)
    }
}

impl<I: BufRead, O: Write> io::Read for ClientInput<'_, I, O> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.taken >= self.pending.len() {
            if self.ended {
                return Ok(0);
            }
            let Some(answer) = self.ask() else {
                self.ended = true;
                return Ok(0);
            };
            self.pending = answer;
            self.taken = 0;
        }
        let rest = self.pending.get(self.taken..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        self.taken += count;
        Ok(count)
    }
}

/// The answer to a request line past `REQUEST_LINE_BYTES`.
fn request_too_long() -> JsonValue {
    protocol_error_text(&bn_catalog::fill(
        "cli",
        "msg.session_request_too_long",
        &[("limit", &bn_limits::session::REQUEST_LINE_BYTES)],
    ))
}

/// A protocol-phase `CONFIG_INVALID` response with the catalog text `key`.
fn protocol_error(key: &str) -> JsonValue {
    protocol_error_text(bn_catalog::text("cli", key))
}

/// A protocol-phase `CONFIG_INVALID` response with `message`.
fn protocol_error_text(message: &str) -> JsonValue {
    json!({
        "ok": false,
        "diagnostics": [{
            "code": bn_diag::DiagId::CONFIG_INVALID.code(),
            "severity": "error",
            "phase": "protocol",
            "message": message,
        }]
    })
}

/// Writes `response` as one line and flushes it to the client.
fn respond(output: &mut impl Write, response: &JsonValue) -> io::Result<()> {
    output.write_all(format!("{response}\n").as_bytes())?;
    output.flush()
}

/// What a turn wrote with `EPRINT`, kept for its answer.
#[derive(Clone, Default)]
struct TurnErrors(std::sync::Arc<std::sync::Mutex<bn_core_text::output_tail::OutputTail>>);

impl TurnErrors {
    /// What the turn wrote, its last bytes kept, leaving none.
    fn text(&self) -> String {
        crate::interactive::held_text(
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        )
    }
}

impl io::Write for TurnErrors {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(true, bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One line per carried variable a turn released (ide-tooling.md,
/// "Interactive sessions").
fn released_notices(released: &[String]) -> String {
    released.iter().fold(String::new(), |mut text, name| {
        text.push_str(&bn_catalog::fill(
            "cli",
            "session.released",
            &[("name", name)],
        ));
        text.push('\n');
        text
    })
}

#[cfg(test)]
#[path = "session_server_tests.rs"]
mod tests;
