//! Debug Adapter Protocol adapter: stdio framing, launch validation,
//! breakpoints/stepping over the interpreter's debug control hook, and the
//! HOST environment composed by `bn_interpret_driver`.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::{
    collections::BTreeMap,
    io::{self, BufRead, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use bn_frontend::{
    frontend_session::FrontendSession,
    module_graph::ModuleGraph,
    prepare::{PrepareError, Prepared, prepare},
};
use serde_json::{Value, json};

mod terminal;
use terminal::{Channel, open_terminal, program_streams, terminal_answer};
mod output;
use output::{ProgramOutput, output_bytes, output_sent, push_output};

mod breakpoints;
use breakpoints::{Registry, arrive, breakpoint_keys, breakpoint_response};
mod conditions;
use conditions::Arrival;
mod evaluation;
use evaluation::{Evaluation, answer_asked, evaluate};
mod views;
use views::{
    RUNTIME_ERROR_FILTER, exception_info, scopes_response, stop_at_exception, variables_response,
};

/// The category of what a breakpoint logs, apart from the program's output.
const LOG_CATEGORY: &str = "console";

const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
/// Bytes reserved for the DAP response envelope around a list.
const RESPONSE_ENVELOPE_RESERVE_BYTES: usize = 4096;
/// Serialized byte ceiling for the list inside one `stackTrace` or `variables`
/// response so `write_message` never exceeds [`MAX_MESSAGE_BYTES`].
const MAX_LIST_RESPONSE_BYTES: usize = MAX_MESSAGE_BYTES - RESPONSE_ENVELOPE_RESERVE_BYTES;
/// The most frames one `stackTrace` response carries (further bounded by
/// [`MAX_LIST_RESPONSE_BYTES`] when frame names or paths are long).
const MAX_STACK_FRAMES: usize = 200;

/// Bytes of one transport header line, its `\r\n` included.
const MAX_HEADER_LINE_BYTES: usize = 1024;

/// Bytes of a launch program or a breakpoint source the adapter reads.
const MAX_SOURCE_BYTES: usize = bn_limits::source::SOURCE_BYTES;

#[derive(Clone, Debug)]
struct DebugFrame {
    function: String,
    depth: usize,
    line: u64,
    source: bn_source::SourceId,
    /// The bindings, captured only when the program stops: a running program
    /// does not copy them at every statement.
    view: Option<bn_interp::DebugView>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default)]
struct SessionState {
    paused: bool,
    pause_requested: bool,
    step: Option<StepMode>,
    /// Where a `next` was requested: it steps over that line, so the line
    /// does not stop it again when a call on it returns.
    step_origin: Option<(bn_source::SourceId, u64)>,
    terminate: bool,
    started: bool,
    stop_on_entry: bool,
    frame: Option<DebugFrame>,
    callers: Vec<DebugFrame>,
    sources: BTreeMap<bn_source::SourceId, std::path::PathBuf>,
    events: Vec<Value>,
    /// Set when the session ends: the event thread drains the queue and stops.
    events_closed: bool,
    /// The client refused `runInTerminal`: the program keeps output events.
    terminal_refused: bool,
    /// The expression of an `evaluate` request, then its answer.
    evaluation: Evaluation,
    /// Bytes of output queued or being written, not yet sent.
    output_pending: usize,
    /// The client turned the `runtimeError` exception filter on.
    stop_on_runtime_error: bool,
    /// The code and message of the runtime error the program is stopped at.
    exception: Option<(String, String)>,
}

/// How a resumed session stops again: after the next line at or above a call
/// depth (`Next`), at the next line or call (`In`), or once the call returns
/// to a depth (`Out`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepMode {
    Next(usize),
    In,
    Out(usize),
}

type SharedSession = Arc<(Mutex<SessionState>, Condvar)>;

/// Runs the bounded DAP lifecycle service over standard input/output.
/// # Errors
///
/// Returns a framing, JSON, or I/O error when the client sends malformed data
/// or the service cannot write a response.
pub fn run_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    run_session(stdin.lock(), io::stdout())
}

/// Runs the bounded DAP lifecycle service over arbitrary reader and writer streams.
/// # Errors
///
/// Returns a framing, JSON, or I/O error when the client sends malformed data
/// or the service cannot write a response.
#[allow(clippy::too_many_lines)]
pub fn run_session<R: BufRead, W: Write + Send + 'static>(
    mut input: R,
    output_writer: W,
) -> Result<(), String> {
    let output = Arc::new(Mutex::new(output_writer));
    let sequence = Arc::new(AtomicU64::new(1));
    let breakpoints = Arc::new(Mutex::new(Registry::new()));
    let mut launched = false;
    let mut configured = false;
    let mut terminated = false;
    let mut run_in_terminal = false;
    let session: SharedSession = Arc::new((Mutex::new(SessionState::default()), Condvar::new()));
    let event_output = Arc::clone(&output);
    let event_session = Arc::clone(&session);
    let event_sequence = Arc::clone(&sequence);
    let pump = thread::spawn(move || {
        loop {
            let events = {
                let (lock, condvar) = &*event_session;
                let Ok(mut state) = lock.lock() else { break };
                while state.events.is_empty() && !state.events_closed {
                    state = match condvar.wait(state) {
                        Ok(state) => state,
                        Err(_) => return,
                    };
                }
                if state.events.is_empty() {
                    break;
                }
                std::mem::take(&mut state.events)
            };
            let sent = output_bytes(&events);
            if let Ok(mut output) = event_output.lock() {
                for mut event in events {
                    if let Some(object) = event.as_object_mut() {
                        object.insert(
                            "seq".into(),
                            json!(event_sequence.fetch_add(1, Ordering::Relaxed)),
                        );
                    }
                    if write_message(&mut *output, &event).is_err() {
                        return;
                    }
                }
                drop(output);
                output_sent(&event_session, sent);
            } else {
                break;
            }
        }
    });
    let pump = EventPump {
        session: Arc::clone(&session),
        handle: Some(pump),
    };
    let mut execution = None;
    while let Some(message) = read_message(&mut input)? {
        if message.get("type").and_then(Value::as_str) == Some("response") {
            terminal_answer(&session, &message);
            continue;
        }
        let request_seq = message.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let command = message.get("command").and_then(Value::as_str).unwrap_or("");
        let (success, body, message_text) = match command {
            "initialize" => {
                run_in_terminal = message
                    .get("arguments")
                    .and_then(|arguments| arguments.get("supportsRunInTerminalRequest"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (true, capabilities(), None)
            }
            "launch" => match validate_launch(&message) {
                Ok(prepared) if !launched && !terminated => {
                    launched = true;
                    let stop_on_entry = message
                        .get("arguments")
                        .and_then(|a| a.get("stopOnEntry"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let program = message["arguments"]["program"]
                        .as_str()
                        .ok_or("launch requires a program path")?
                        .to_owned();
                    let state = Arc::clone(&session);
                    if let Ok(mut state_guard) = state.0.lock() {
                        state_guard.stop_on_entry = stop_on_entry;
                    }
                    let terminal = if run_in_terminal {
                        open_terminal(&session)
                    } else {
                        None
                    };
                    match start_program(
                        prepared,
                        program,
                        state,
                        Arc::clone(&breakpoints),
                        terminal,
                    ) {
                        Ok(handle) => {
                            execution = Some(handle);
                            (true, json!({}), None)
                        }
                        Err(error) => (false, json!({}), Some(error.to_string())),
                    }
                }
                Ok(_) => (
                    false,
                    json!({}),
                    Some("launch is not valid in the current state".into()),
                ),
                Err(error) => (false, json!({}), Some(error)),
            },
            "configurationDone" if launched && !terminated && !configured => {
                configured = true;
                (true, json!({}), None)
            }
            "configurationDone" => (
                false,
                json!({}),
                Some("configurationDone requires launch".into()),
            ),
            "continue" => {
                resume_session(&session, None);
                (true, json!({"allThreadsContinued": true}), None)
            }
            "pause" => {
                request_pause(&session);
                (true, json!({}), None)
            }
            "next" => {
                let depth = current_depth(&session);
                resume_session(&session, Some(StepMode::Next(depth)));
                (true, json!({}), None)
            }
            "stepIn" => {
                resume_session(&session, Some(StepMode::In));
                (true, json!({}), None)
            }
            "stepOut" => {
                let depth = current_depth(&session);
                resume_session(&session, Some(StepMode::Out(depth.saturating_sub(1))));
                (true, json!({}), None)
            }
            "threads" => (true, json!({"threads": [{"id": 1, "name": "Start"}]}), None),
            "stackTrace" => (true, stack_response(&session, &message), None),
            "scopes" => (true, scopes_response(&session, &message), None),
            "variables" => (true, variables_response(&session, &message), None),
            "evaluate" => match evaluate(&session, &message) {
                Ok(body) => (true, body, None),
                Err(refusal) => (false, json!({}), Some(refusal)),
            },
            "disconnect" | "terminate" => {
                terminate_session(&session);
                terminated = true;
                (true, json!({}), None)
            }
            "setBreakpoints" => {
                let response = breakpoints.lock().map_or_else(
                    |_| json!({"breakpoints": []}),
                    |mut registry| breakpoint_response(&message, &mut registry),
                );
                (true, response, None)
            }
            "setExceptionBreakpoints" => {
                let on = message
                    .get("arguments")
                    .and_then(|arguments| arguments.get("filters"))
                    .and_then(Value::as_array)
                    .is_some_and(|filters| {
                        filters.iter().any(|filter| filter == RUNTIME_ERROR_FILTER)
                    });
                if let Ok(mut state) = session.0.lock() {
                    state.stop_on_runtime_error = on;
                }
                (true, json!({"breakpoints": []}), None)
            }
            "exceptionInfo" => match exception_info(&session) {
                Some(body) => (true, body, None),
                None => (
                    false,
                    json!({}),
                    Some(bn_catalog::text("protocol", "debug.not_at_exception").to_string()),
                ),
            },
            _ => (false, json!({}), Some("request is not implemented".into())),
        };
        let response_sequence = sequence.fetch_add(1, Ordering::Relaxed);
        let mut output_guard = output
            .lock()
            .map_err(|_| "DAP output lock poisoned".to_string())?;
        write_message(
            &mut *output_guard,
            &json!({
                "seq": response_sequence,
                "type": "response",
                "request_seq": request_seq,
                "success": success,
                "command": command,
                "message": message_text,
                "body": body,
            }),
        )?;
        if command == "disconnect" || command == "terminate" {
            break;
        }
    }
    terminate_session(&session);
    if let Some(handle) = execution {
        let _ = handle.join();
    }
    drop(pump);
    Ok(())
}

/// What the adapter supports, the body of the `initialize` response.
fn capabilities() -> Value {
    json!({
        "supportsConfigurationDoneRequest": true,
        "supportsTerminateRequest": true,
        "supportsEvaluateForHovers": true,
        "supportsExceptionInfoRequest": true,
        "supportsConditionalBreakpoints": true,
        "supportsHitConditionalBreakpoints": true,
        "supportsLogPoints": true,
        "exceptionBreakpointFilters": [{
            "filter": RUNTIME_ERROR_FILTER,
            "label": bn_catalog::text("protocol", "debug.runtime_error_filter"),
            "default": true
        }]
    })
}

/// Ends the event thread when the session ends, on every exit path: it
/// closes the queue, wakes the thread, which writes what is left, and joins it.
struct EventPump {
    session: SharedSession,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for EventPump {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.session;
        if let Ok(mut state) = lock.lock() {
            state.events_closed = true;
        }
        condvar.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn validate_launch(message: &Value) -> Result<Prepared, String> {
    let program = message
        .get("arguments")
        .and_then(|arguments| arguments.get("program"))
        .and_then(Value::as_str)
        .ok_or_else(|| "launch requires a program path".to_string())?;
    if !std::path::Path::new(program)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("bn"))
    {
        return Err("launch program must have a .bn extension".into());
    }
    let metadata = std::fs::metadata(program)
        .map_err(|error| format!("cannot open launch program: {error}"))?;
    if !metadata.is_file() {
        return Err("launch program is not a regular file".into());
    }
    if metadata.len() > u64::try_from(MAX_SOURCE_BYTES).unwrap_or(u64::MAX) {
        return Err("launch program exceeds 8 MiB".into());
    }
    let prepared = prepare_program(program).map_err(|error| match error {
        PrepareError::Load(error) => {
            format!("cannot load launch program: {}", error.diagnostic.message)
        }
        PrepareError::Semantic { graph, error } => format!(
            "launch semantic analysis failed: {}",
            bn_frontend::module_graph::spell_diagnostic_text(
                &error.diagnostic.message,
                error.diagnostic.span.start().source_id,
                &graph
            )
        ),
        PrepareError::Lower { graph, diagnostic } => {
            format!(
                "launch lowering failed: {}",
                bn_frontend::module_graph::spell_diagnostic_text(
                    &diagnostic.message,
                    diagnostic.span.start().source_id,
                    &graph
                )
            )
        }
    })?;
    if prepared.graph.modules.len() > 256 {
        return Err("launch module graph exceeds 256 modules".into());
    }
    Ok(prepared)
}

/// The DAP has no options: the entry file alone names the program.
fn prepare_program(path: &str) -> Result<Prepared, PrepareError> {
    let mut session = FrontendSession::default();
    prepare(path, &mut session, &BTreeMap::new(), &[])
}

#[cfg(test)]
fn execute_program(
    path: &str,
    session: &SharedSession,
    breakpoints: &Arc<Mutex<Registry>>,
) -> Result<u8, String> {
    let prepared = prepare_program(path).map_err(|error| error.diagnostic().message.clone())?;
    execute_prepared(&prepared, path, session, breakpoints, None)
        .map_err(|error| error.message.to_string())
}

/// Moves `frame` to the statement the hook reports and tells whether that is
/// a new line, depth or function, and whether a call only came back to the line
/// that made it. The frame is updated in place: the name is
/// copied only when the function changes, the bindings only when the program
/// stops.
fn advance_frame(
    state: &mut SessionState,
    function: &str,
    depth: usize,
    span: bn_source::Span,
) -> (bool, bool) {
    let line = u64::try_from(span.start().line).unwrap_or(u64::MAX);
    let source = span.start().source_id;
    if state
        .frame
        .as_ref()
        .is_some_and(|frame| frame.depth < depth)
        && let Some(mut caller) = state.frame.take()
    {
        caller.view = None;
        state.callers.push(caller);
    }
    let mut returned = false;
    while let Some(caller) = state.callers.pop_if(|caller| caller.depth >= depth) {
        returned = caller.depth == depth
            && caller.line == line
            && caller.source == source
            && caller.function == function;
    }
    let frame = &mut state.frame;
    if let Some(current) = frame.as_mut() {
        let same_function = current.function == function;
        let changed = line != current.line
            || depth != current.depth
            || source != current.source
            || !same_function;
        if !same_function {
            function.clone_into(&mut current.function);
        }
        current.depth = depth;
        current.line = line;
        current.source = source;
        current.view = None;
        return (changed, returned);
    }
    *frame = Some(DebugFrame {
        function: function.to_owned(),
        depth,
        line,
        source,
        view: None,
    });
    (true, false)
}

/// Starts the program `launch` prepared on a BN program thread, as `bni run`
/// uses (same stack and budget, so the debugger reaches the same depth);
/// when it ends, queues the `exited` and `terminated` events.
fn start_program(
    prepared: Prepared,
    program: String,
    session: SharedSession,
    breakpoints: Arc<Mutex<Registry>>,
    terminal: Option<Channel>,
) -> io::Result<thread::JoinHandle<()>> {
    bn_interp::spawn_program_thread("bni-dap", move || {
        let console = terminal
            .as_ref()
            .and_then(|channel| channel.connect(&session));
        drop(terminal);
        let result = execute_prepared(&prepared, &program, &session, &breakpoints, console);
        let (lock, condvar) = &*session;
        if let Ok(mut state) = lock.lock() {
            let status = match result {
                Ok(status) => status,
                Err(diagnostic) => {
                    push_output(
                        &mut state,
                        "stderr",
                        &stopping_diagnostic(&diagnostic, &prepared.graph),
                    );
                    bn_cli::output::runtime_error_status(diagnostic.code)
                }
            };
            state.events.push(json!({
                "type": "event",
                "event": "exited",
                "body": {"exitCode": status},
            }));
            state
                .events
                .push(json!({"type": "event", "event": "terminated", "body": {}}));
        }
        condvar.notify_all();
    })
}

/// Pauses the program at its statement and tells the client `reason` and,
/// for a condition that failed, `why`.
fn stop(
    state: &mut SessionState,
    reason: &str,
    why: Option<String>,
    pause: &dyn bn_interp::DebugPause,
) {
    state.started = true;
    state.step = None;
    state.pause_requested = false;
    state.paused = true;
    if let Some(frame) = state.frame.as_mut() {
        frame.view = Some(pause.view());
    }
    let mut body = json!({"reason": reason, "threadId": 1});
    if let Some(why) = why {
        body["text"] = json!(why);
    }
    state
        .events
        .push(json!({"type": "event", "event": "stopped", "body": body}));
}

/// Runs a program `launch` already prepared, under the debug hook: it stops
/// at breakpoints of any of its sources, at steps and on pause requests.
fn execute_prepared(
    prepared: &Prepared,
    path: &str,
    session: &SharedSession,
    breakpoints: &Arc<Mutex<Registry>>,
    console: Option<std::net::TcpStream>,
) -> Result<u8, bn_diag::Diagnostic> {
    let module = &prepared.validated;
    let keys = breakpoint_keys(prepared, path);
    if let Ok(mut state) = session.0.lock() {
        state.sources = sources_of(prepared);
        state.callers.clear();
        state.frame = None;
    }
    let (mut input, mut output) = program_streams(session, console);
    let session_for_hook = Arc::clone(session);
    let log = ProgramOutput::new(Arc::clone(session), LOG_CATEGORY);
    let breakpoints = Arc::clone(breakpoints);
    let mut control = move |function: &str,
                            depth: usize,
                            span: bn_source::Span,
                            pause: &dyn bn_interp::DebugPause| {
        let (lock, condvar) = &*session_for_hook;
        let Ok(mut state) = lock.lock() else {
            return bn_interp::DebugDecision::Terminate;
        };
        let prev_depth = state.frame.as_ref().map_or(0, |f| f.depth);
        let cur_line = u64::try_from(span.start().line).unwrap_or(u64::MAX);
        let (line_changed, returned) = advance_frame(&mut state, function, depth, span);
        let arrival = match keys.get(&span.start().source_id) {
            Some(keys) if line_changed && !returned => {
                arrive(&breakpoints, keys, span, prepared, pause)
            }
            _ => Arrival::Pass,
        };
        if let Arrival::Log(line) = &arrival {
            drop(state);
            log.send(line);
            let Ok(relocked) = lock.lock() else {
                return bn_interp::DebugDecision::Terminate;
            };
            state = relocked;
        }
        let at_breakpoint = matches!(arrival, Arrival::Stop(_));
        let pause_requested = state.pause_requested;
        let step_pause = match state.step {
            Some(StepMode::Next(target)) => {
                depth < target
                    || (depth == target
                        && line_changed
                        && state.step_origin != Some((span.start().source_id, cur_line)))
            }
            Some(StepMode::In) => line_changed || depth > prev_depth,
            Some(StepMode::Out(target)) => depth <= target && (depth < prev_depth || line_changed),
            None => false,
        };
        let should_stop_entry = state.stop_on_entry && !state.started;
        if should_stop_entry || step_pause || at_breakpoint || pause_requested {
            let reason = if at_breakpoint {
                "breakpoint"
            } else if pause_requested {
                "pause"
            } else if should_stop_entry {
                "entry"
            } else {
                "step"
            };
            let why = match arrival {
                Arrival::Stop(why) => why,
                _ => None,
            };
            stop(&mut state, reason, why, pause);
            condvar.notify_all();
        } else if !state.started {
            state.started = true;
        }
        while state.paused && !state.terminate {
            if answer_asked(&mut state, prepared, pause) {
                condvar.notify_all();
            }
            state = match condvar.wait(state) {
                Ok(guard) => guard,
                Err(_) => return bn_interp::DebugDecision::Terminate,
            };
        }
        if state.terminate {
            bn_interp::DebugDecision::Terminate
        } else {
            bn_interp::DebugDecision::Continue
        }
    };
    let scopes = bn_frontend::binding_scopes::BindingScopes::new(&prepared.graph, &prepared.models);
    let mut trap = |error: &bn_diag::Diagnostic, frames: &[bn_interp::DebugTrapFrame]| {
        stop_at_exception(session, error, &headline(error, prepared), frames);
    };
    bn_interp::execute_validated_with_host_debugger(
        module,
        &mut *input,
        &mut *output,
        &debugged_host(path, session, &prepared.graph),
        &mut control,
        &mut trap,
        &|symbol, span| scopes.reaches(symbol, span),
    )
}

/// The host a debugged program runs with. `EPRINT` and the diagnostics of its
/// tasks are `output` events with category `stderr`, with or without the
/// program terminal (ide-tooling.md).
fn debugged_host(
    path: &str,
    session: &SharedSession,
    graph: &Arc<ModuleGraph>,
) -> bn_interp::HostEnv {
    let errors = output::ProgramOutput::new(Arc::clone(session), "stderr");
    let graph = Arc::clone(graph);
    bn_interpret_driver::environment::HostEnvDefaults::with_default_providers(
        bn_interp::HostEnv::system(vec![path.to_owned()])
            .with_error_stream(bn_interp::error_stream::ErrorStream::new(errors)),
    )
    .with_run_diagnostics(Arc::new(move |diagnostic| {
        diagnostic_text(diagnostic, &graph)
    }))
}

/// The path of each source of the program, by source id.
fn sources_of(prepared: &Prepared) -> BTreeMap<bn_source::SourceId, std::path::PathBuf> {
    prepared
        .graph
        .modules
        .iter()
        .map(|module| (module.source.source_id, module.path.clone()))
        .collect()
}

/// The diagnostic a debugged program stopped with, as `bni run` writes it to
/// standard error (ide-tooling.md): rendered against the program's module
/// graph, with its line ending.
fn stopping_diagnostic(diagnostic: &bn_diag::Diagnostic, graph: &ModuleGraph) -> String {
    format!("{}\n", diagnostic_text(diagnostic, graph))
}

fn diagnostic_text(diagnostic: &bn_diag::Diagnostic, graph: &ModuleGraph) -> String {
    let mut interpreter = bn_interpret_driver::options::InterpreterOptions::default();
    let root = graph.modules.first();
    let program = root.map(|root| root.path.display().to_string());
    let options = program
        .map(|program| bn_cli::options::parse_options(std::iter::once(program), &mut interpreter));
    match (options, root) {
        (Some(Ok(options)), Some(root)) => {
            bn_cli::diagnostics::present_diagnostic(diagnostic, &root.source, Some(graph), &options)
        }
        _ => diagnostic.message.to_string(),
    }
}

/// The message of `diagnostic` as `bni run` writes it in its first line,
/// without the `error[CODE]: ` prefix.
fn headline(diagnostic: &bn_diag::Diagnostic, prepared: &Prepared) -> String {
    let rendered = stopping_diagnostic(diagnostic, &prepared.graph);
    let first = rendered.lines().next().unwrap_or_default();
    first
        .split_once("]: ")
        .map_or(first, |(_, message)| message)
        .to_owned()
}

fn resume_session(session: &SharedSession, step: Option<StepMode>) {
    let (lock, condvar) = &**session;
    if let Ok(mut state) = lock.lock() {
        state.step = step;
        state.step_origin = state.frame.as_ref().map(|frame| (frame.source, frame.line));
        state.exception = None;
        state.paused = false;
        state
            .events
            .push(json!({"type": "event", "event": "continued", "body": {"threadId": 1}}));
        condvar.notify_all();
    }
}

fn current_depth(session: &SharedSession) -> usize {
    let (lock, _) = &**session;
    lock.lock()
        .ok()
        .and_then(|state| state.frame.as_ref().map(|frame| frame.depth))
        .unwrap_or(0)
}

fn request_pause(session: &SharedSession) {
    let (lock, condvar) = &**session;
    if let Ok(mut state) = lock.lock() {
        state.pause_requested = true;
        condvar.notify_all();
    }
}

fn terminate_session(session: &SharedSession) {
    let (lock, condvar) = &**session;
    if let Ok(mut state) = lock.lock() {
        state.terminate = true;
        state.paused = false;
        condvar.notify_all();
    }
}

/// The `stackTrace` page the request names: `startFrame` and `levels` as the
/// DAP defines them, never more than [`MAX_STACK_FRAMES`] frames, so the
/// response fits one message however deep the program is; `totalFrames`
/// counts the whole stack so the editor can ask for the next page.
fn stack_response(session: &SharedSession, request: &Value) -> Value {
    let arguments = request.get("arguments");
    let start = arguments
        .and_then(|arguments| arguments.get("startFrame"))
        .and_then(Value::as_u64)
        .and_then(|start| usize::try_from(start).ok())
        .unwrap_or(0);
    let levels = arguments
        .and_then(|arguments| arguments.get("levels"))
        .and_then(Value::as_u64)
        .and_then(|levels| usize::try_from(levels).ok())
        .filter(|levels| *levels > 0)
        .map_or(MAX_STACK_FRAMES, |levels| levels.min(MAX_STACK_FRAMES));
    let Some(state) = session.0.lock().ok().filter(|state| state.paused) else {
        return json!({"stackFrames": [], "totalFrames": 0});
    };
    let total = usize::from(state.frame.is_some()) + state.callers.len();
    let mut frames = Vec::new();
    let mut used_bytes = 0_usize;
    for (frame, id) in state
        .frame
        .iter()
        .chain(state.callers.iter().rev())
        .zip(1_u64..)
        .skip(start)
        .take(levels)
    {
        let mut name = frame.function.clone();
        let mut value = json!({"id": id, "line": frame.line, "column": 1});
        if let Some(path) = state.sources.get(&frame.source) {
            if let Some((prefix, member)) = frame.function.split_once('.')
                && prefix
                    .strip_prefix('#')
                    .is_some_and(|index| index.parse::<u32>().is_ok())
                && let Some(module) = path.file_stem().and_then(|stem| stem.to_str())
            {
                name = format!("{module}.{member}");
            }
            let mut source = json!({"name": path.file_name().map(|name| name.to_string_lossy())});
            // A path that is not UTF-8 cannot be sent as a JSON string the
            // editor could open; the frame keeps its name and line.
            if let Some(text) = path.to_str() {
                source["path"] = json!(text);
            }
            value["source"] = source;
        }
        value["name"] = json!(name);
        let frame_bytes = serde_json::to_vec(&value).map_or(0, |buf| buf.len()) + 1;
        if !frames.is_empty() && used_bytes.saturating_add(frame_bytes) > MAX_LIST_RESPONSE_BYTES {
            break;
        }
        used_bytes = used_bytes.saturating_add(frame_bytes);
        frames.push(value);
    }
    json!({"stackFrames": frames, "totalFrames": total})
}

fn read_message(input: &mut impl BufRead) -> Result<Option<Value>, String> {
    let mut length = None;
    loop {
        let mut line = String::new();
        // A header line is read at most one byte past its ceiling.
        let cap = u64::try_from(MAX_HEADER_LINE_BYTES).unwrap_or(u64::MAX);
        let read = io::Read::take(&mut *input, cap.saturating_add(1))
            .read_line(&mut line)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Ok(None);
        }
        if read > MAX_HEADER_LINE_BYTES {
            return Err(bn_catalog::fill(
                "protocol",
                "transport.header_too_long",
                &[("protocol", &"DAP"), ("limit", &MAX_HEADER_LINE_BYTES)],
            ));
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "invalid Content-Length")?,
            );
        }
    }
    let length = length.ok_or("missing Content-Length")?;
    if length > MAX_MESSAGE_BYTES {
        return Err("DAP message exceeds 1 MiB".into());
    }
    let mut payload = vec![0; length];
    input
        .read_exact(&mut payload)
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&payload)
        .map(Some)
        .map_err(|error| format!("invalid DAP JSON: {error}"))
}

fn write_message(output: &mut impl Write, value: &Value) -> Result<(), String> {
    let payload = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if payload.len() > MAX_MESSAGE_BYTES {
        return Err("DAP response exceeds 1 MiB".into());
    }
    write!(output, "Content-Length: {}\r\n\r\n", payload.len())
        .map_err(|error| error.to_string())?;
    output
        .write_all(&payload)
        .map_err(|error| error.to_string())?;
    output.flush().map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
