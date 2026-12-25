// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The threads of the debugger (ide-tooling.md, "Threads"): one for each run
//! of the program's code, `Start` and every task and callback. A run keeps its
//! own stack and hands it to the session while the program is stopped in it.

use super::breakpoints::{Registry, arrive};
use super::conditions::Arrival;
use super::evaluation::answer_asked;
use super::output::ProgramOutput;
use super::views::MessageList;
use super::{DebugFrame, LOG_CATEGORY, SessionState, SharedSession, StepMode, headline};
use bn_frontend::binding_scopes::BindingScopes;
use bn_frontend::prepare::Prepared;
use bn_interp::{DebugDecision, DebugPause, DebugRun, DebugTrapFrame, Debugger};
use bn_limits::debug::THREAD_EVENTS_PENDING;
use bn_source::{SourceId, Span};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// The number of the run of `Start`.
pub(super) const START: u64 = 1;
const START_NAME: &str = "Start";

/// The program under the debugger, shared by its runs.
pub(super) struct Debuggee {
    prepared: Arc<Prepared>,
    /// What each source is called in the breakpoints.
    keys: HashMap<SourceId, Vec<String>>,
    scopes: BindingScopes,
    session: SharedSession,
    breakpoints: Arc<Mutex<Registry>>,
}

impl Debuggee {
    pub(super) fn new(
        prepared: Arc<Prepared>,
        keys: HashMap<SourceId, Vec<String>>,
        session: SharedSession,
        breakpoints: Arc<Mutex<Registry>>,
    ) -> Self {
        let scopes = BindingScopes::new(&prepared.graph, &prepared.models);
        Self {
            prepared,
            keys,
            scopes,
            session,
            breakpoints,
        }
    }

    /// `function` as the program names it.
    fn shown(&self, function: &str) -> String {
        let functions = &self.prepared.validated.functions;
        let source = functions
            .iter()
            .find(|known| known.name == function)
            .map(|known| known.span.start().source_id);
        let module = self
            .prepared
            .graph
            .modules
            .iter()
            .find(|module| Some(module.source.source_id) == source);
        shown_function(function, module.map(|module| module.path.as_path()))
    }
}

/// `function` as the program names it: the IR writes a function of an imported
/// module as `#3.Name`, and `path` is the file of that module.
pub(super) fn shown_function(function: &str, path: Option<&std::path::Path>) -> String {
    let member = function.split_once('.').filter(|(prefix, _)| {
        prefix
            .strip_prefix('#')
            .is_some_and(|index| index.parse::<u32>().is_ok())
    });
    let module = path
        .and_then(std::path::Path::file_stem)
        .and_then(std::ffi::OsStr::to_str);
    match (member, module) {
        (Some((_, member)), Some(module)) => format!("{module}.{member}"),
        _ => function.to_owned(),
    }
}

/// Gives each task and callback of the program its thread.
pub(super) struct Runs(pub(super) Arc<Debuggee>);

impl Debugger for Runs {
    fn begin(&self, function: &str) -> Box<dyn DebugRun> {
        let name = self.0.shown(function);
        let (lock, condvar) = &*self.0.session;
        // A poisoned session ends the run at its first statement.
        // One that begins after the end of the program is no thread either.
        let mut number = 0;
        if let Ok(state) = lock.lock()
            && let Ok(mut state) = condvar.wait_while(state, |state| {
                state.events.len() >= THREAD_EVENTS_PENDING
                    && !state.terminate
                    && !state.events_closed
            })
            && !state.terminate
        {
            number = state.last_run.max(START) + 1;
            state.last_run = number;
            state.runs.insert(number, format!("{name} #{number}"));
            thread_event(&mut state, "started", number);
            condvar.notify_all();
        }
        Box::new(Run::new(Arc::clone(&self.0), number))
    }
}

fn thread_event(state: &mut SessionState, reason: &str, thread: u64) {
    state.events.push(json!({
        "type": "event",
        "event": "thread",
        "body": {"reason": reason, "threadId": thread},
    }));
}

/// The program ended, and with it every run it left.
pub(super) fn end_runs(state: &mut SessionState) {
    state.terminate = true;
    state.paused = false;
    for number in std::mem::take(&mut state.runs).into_keys() {
        thread_event(state, "exited", number);
    }
}

/// The live threads, as many as one message holds.
pub(super) fn threads_response(session: &SharedSession) -> Value {
    let mut threads = MessageList::default();
    threads.push(json!({"id": START, "name": START_NAME}));
    if let Ok(state) = session.0.lock() {
        for (number, name) in &state.runs {
            if !threads.push(json!({"id": number, "name": name})) {
                break;
            }
        }
    }
    json!({"threads": threads.into_values()})
}

/// The functions a run is in, the innermost in `frame`.
#[derive(Default)]
struct Stack {
    frame: Option<DebugFrame>,
    callers: Vec<DebugFrame>,
}

impl Stack {
    /// Moves to the statement the run comes to and tells whether that is a new
    /// line, depth or function, and whether a call only came back to the line
    /// that made it. The frame is updated in place: the name is copied only
    /// when the function changes, the bindings only when the program stops.
    fn advance(&mut self, function: &str, depth: usize, span: Span) -> (bool, bool) {
        let line = line_of(span);
        let source = span.start().source_id;
        if self.frame.as_ref().is_some_and(|frame| frame.depth < depth)
            && let Some(mut caller) = self.frame.take()
        {
            caller.view = None;
            self.callers.push(caller);
        }
        let mut returned = false;
        while let Some(caller) = self.callers.pop_if(|caller| caller.depth >= depth) {
            returned = caller.depth == depth
                && caller.line == line
                && caller.source == source
                && caller.function == function;
        }
        if let Some(current) = self.frame.as_mut() {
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
        self.frame = Some(DebugFrame {
            function: function.to_owned(),
            depth,
            line,
            source,
            view: None,
        });
        (true, false)
    }

    /// Exchanges this stack with the one the session shows.
    const fn exchange(&mut self, state: &mut SessionState) {
        std::mem::swap(&mut self.frame, &mut state.frame);
        std::mem::swap(&mut self.callers, &mut state.callers);
    }
}

fn line_of(span: Span) -> u64 {
    u64::try_from(span.start().line).unwrap_or(u64::MAX)
}

/// One run of the program's code; its thread ends with it.
pub(super) struct Run {
    debuggee: Arc<Debuggee>,
    number: u64,
    stack: RefCell<Stack>,
    log: ProgramOutput,
}

/// The session, held by a run of a program that goes on.
type Running<'a> = Option<MutexGuard<'a, SessionState>>;

impl Run {
    pub(super) fn new(debuggee: Arc<Debuggee>, number: u64) -> Self {
        let log = ProgramOutput::new(Arc::clone(&debuggee.session), LOG_CATEGORY);
        Self {
            debuggee,
            number,
            stack: RefCell::default(),
            log,
        }
    }

    /// Waits while the program is stopped, and until the run it stopped in has
    /// its stack back; `None` when the program ends.
    fn running(&self) -> Running<'_> {
        let (lock, condvar) = &*self.debuggee.session;
        let state = lock.lock().ok()?;
        let state = condvar
            .wait_while(state, |state| {
                (state.paused || state.frame.is_some()) && !state.terminate
            })
            .ok()?;
        (!state.terminate).then_some(state)
    }

    /// Whether the step the client asked for ends here.
    fn ends_step(
        &self,
        state: &SessionState,
        before: usize,
        depth: usize,
        line_changed: bool,
        span: Span,
    ) -> bool {
        if state.stopped.unwrap_or(START) != self.number {
            return false;
        }
        match state.step {
            Some(StepMode::Next(target)) => {
                depth < target
                    || (depth == target
                        && line_changed
                        && state.step_origin != Some((span.start().source_id, line_of(span))))
            }
            Some(StepMode::In) => line_changed || depth > before,
            Some(StepMode::Out(target)) => depth <= target && (depth < before || line_changed),
            None => false,
        }
    }

    /// Stops the program in this run and tells the client `reason` and, for a
    /// condition that failed, `why`; then waits, answering what the client
    /// asks of `pause`, until it resumes or ends the program.
    fn stop<'run>(
        &'run self,
        mut state: MutexGuard<'run, SessionState>,
        reason: &str,
        why: Option<String>,
        pause: Option<&dyn DebugPause>,
    ) -> Running<'run> {
        let condvar = &self.debuggee.session.1;
        let mut stack = self.stack.borrow_mut();
        if let (Some(frame), Some(pause)) = (stack.frame.as_mut(), pause) {
            frame.view = Some(pause.view());
        }
        stack.exchange(&mut state);
        state.stopped = Some(self.number);
        state.started = true;
        state.step = None;
        state.pause_requested = false;
        state.paused = true;
        let mut body = json!({
            "reason": reason, "threadId": self.number, "allThreadsStopped": true
        });
        if let Some(why) = why {
            body["text"] = json!(why);
        }
        state
            .events
            .push(json!({"type": "event", "event": "stopped", "body": body}));
        condvar.notify_all();
        while state.paused && !state.terminate {
            if let Some(pause) = pause
                && answer_asked(&mut state, &self.debuggee.prepared, pause)
            {
                condvar.notify_all();
            }
            state = condvar.wait(state).ok()?;
        }
        stack.exchange(&mut state);
        condvar.notify_all();
        (!state.terminate).then_some(state)
    }

    /// Stops the program at the runtime error that ends this run, when the
    /// client turned the filter on: each frame the error left gets its
    /// bindings, matched by call depth.
    pub(super) fn fail(&self, error: &bn_diag::Diagnostic, frames: &[DebugTrapFrame]) {
        let Some(mut state) = self.running().filter(|state| state.stop_on_runtime_error) else {
            return;
        };
        {
            let stack = &mut *self.stack.borrow_mut();
            for frame in stack.frame.iter_mut().chain(&mut stack.callers) {
                frame.view = frames
                    .iter()
                    .find(|kept| kept.depth == frame.depth)
                    .map(|kept| kept.view.clone());
            }
        }
        let description = headline(error, &self.debuggee.prepared);
        state.exception = Some((error.code.to_owned(), description));
        self.stop(state, "exception", None, None);
    }

    /// What [`DebugRun::arrive`] decides, `None` to end the run.
    fn come_to(
        &self,
        function: &str,
        depth: usize,
        span: Span,
        pause: &dyn DebugPause,
    ) -> Running<'_> {
        let debuggee = &*self.debuggee;
        let (before, line_changed, returned) = {
            let mut stack = self.stack.borrow_mut();
            let before = stack.frame.as_ref().map_or(0, |frame| frame.depth);
            let (line_changed, returned) = stack.advance(function, depth, span);
            (before, line_changed, returned)
        };
        let mut state = self.running()?;
        let arrival = match debuggee.keys.get(&span.start().source_id) {
            Some(keys) if line_changed && !returned => {
                arrive(&debuggee.breakpoints, keys, span, &debuggee.prepared, pause)
            }
            _ => Arrival::Pass,
        };
        let mut why = None;
        let mut at_breakpoint = false;
        match arrival {
            Arrival::Pass => {}
            Arrival::Stop(reason) => (at_breakpoint, why) = (true, reason),
            Arrival::Log(line) => {
                drop(state);
                self.log.send(&line);
                state = self.running()?;
            }
        }
        let at_entry = state.stop_on_entry && !state.started;
        let reason = if at_breakpoint {
            "breakpoint"
        } else if state.pause_requested {
            "pause"
        } else if at_entry {
            "entry"
        } else if self.ends_step(&state, before, depth, line_changed, span) {
            "step"
        } else {
            state.started = true;
            return Some(state);
        };
        self.stop(state, reason, why, Some(pause))
    }
}

impl DebugRun for Run {
    fn arrive(
        &self,
        function: &str,
        depth: usize,
        span: Span,
        pause: &dyn DebugPause,
    ) -> DebugDecision {
        if self.come_to(function, depth, span, pause).is_some() {
            DebugDecision::Continue
        } else {
            DebugDecision::Terminate
        }
    }

    fn reaches(&self, symbol: bn_interp::SymbolId, span: Span) -> bool {
        self.debuggee.scopes.reaches(symbol, span)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.debuggee.session;
        if let Ok(mut state) = lock.lock()
            && state.runs.remove(&self.number).is_some()
            && !state.events_closed
        {
            thread_event(&mut state, "exited", self.number);
            condvar.notify_all();
        }
    }
}
