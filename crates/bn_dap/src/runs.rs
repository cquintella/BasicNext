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
use super::threads::{Numbers, START, SharedStack, Standing, Thread, line_of};
use super::{LOG_CATEGORY, SessionState, SharedSession, StepMode, headline};
use bn_frontend::binding_scopes::BindingScopes;
use bn_frontend::prepare::Prepared;
use bn_interp::{DebugDecision, DebugPause, DebugRun, DebugTrapFrame, DebugView, Debugger};
use bn_limits::debug::THREAD_EVENTS_PENDING;
use bn_source::{SourceId, Span};
use serde_json::json;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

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
        let stack = SharedStack::default();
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
            let thread = Thread::new(format!("{name} #{number}"), stack.clone());
            state.runs.insert(number, thread);
            thread_event(&mut state, "started", number);
            condvar.notify_all();
        }
        Box::new(Run::new(Arc::clone(&self.0), number, stack))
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
        if number != START {
            thread_event(state, "exited", number);
        }
    }
}

/// One run of the program's code; its thread ends with it.
pub(super) struct Run {
    debuggee: Arc<Debuggee>,
    number: u64,
    stack: SharedStack,
    /// The instruction it made last may wait.
    waited: Cell<bool>,
    /// The client was shown this run before the statement it comes to.
    held: Cell<bool>,
    log: ProgramOutput,
}

/// The session, held by a run of a program that goes on.
type Running<'a> = Option<MutexGuard<'a, SessionState>>;

impl Run {
    /// The run of `Start`, a thread from here on.
    pub(super) fn start(debuggee: Arc<Debuggee>) -> Self {
        let stack = SharedStack::default();
        if let Ok(mut state) = debuggee.session.0.lock() {
            let thread = Thread::new(String::new(), stack.clone());
            state.runs.insert(START, thread);
        }
        Self::new(debuggee, START, stack)
    }

    fn new(debuggee: Arc<Debuggee>, number: u64, stack: SharedStack) -> Self {
        let log = ProgramOutput::new(Arc::clone(&debuggee.session), LOG_CATEGORY);
        Self {
            debuggee,
            number,
            stack,
            waited: Cell::new(false),
            held: Cell::new(false),
            log,
        }
    }

    /// Waits while the program is stopped, and until the run it stopped in has
    /// its stack back; `None` when the program ends. With the `pause` of its
    /// next statement, this run shows its bindings and answers the client there.
    fn running(&self, pause: Option<&dyn DebugPause>) -> Running<'_> {
        let (lock, condvar) = &*self.debuggee.session;
        let mut state = lock.lock().ok()?;
        let mut shown = false;
        while (state.paused || state.frame.is_some()) && !state.terminate {
            if let Some(pause) = pause.filter(|_| state.paused) {
                if !shown {
                    self.show(pause.view());
                    self.stand(&mut state, Standing::Stopped);
                    shown = true;
                }
                self.answer(&mut state, pause);
            }
            state = condvar.wait(state).ok()?;
        }
        if shown {
            self.held.set(true);
            self.stand(&mut state, Standing::Moving);
        }
        (!state.terminate).then_some(state)
    }

    /// Tells the session, and who waits for this run to stand still, where it is.
    fn stand(&self, state: &mut SessionState, standing: Standing) {
        if let Some(thread) = state.runs.get_mut(&self.number) {
            thread.standing = standing;
            // Only a stopped program has a client that waits for this.
            if state.paused {
                self.debuggee.session.1.notify_all();
            }
        }
    }

    /// Keeps `view` as what the innermost frame shows.
    fn show(&self, view: DebugView) {
        if let Some(frame) = self.stack.lock().frame.as_mut() {
            frame.view = Some(view);
        }
    }

    /// Answers the expression the client asked of this run, if there is one.
    fn answer(&self, state: &mut SessionState, pause: &dyn DebugPause) {
        if answer_asked(state, self.number, &self.debuggee.prepared, pause) {
            self.debuggee.session.1.notify_all();
        }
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
        if state.stepper != self.number {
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
        if let Some(pause) = pause {
            self.show(pause.view());
        }
        self.stack.lock().exchange(&mut state);
        state.stopped = Some(self.number);
        state.numbers = Numbers::default();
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
            if let Some(pause) = pause {
                self.answer(&mut state, pause);
            }
            state = condvar.wait(state).ok()?;
        }
        self.stack.lock().exchange(&mut state);
        condvar.notify_all();
        (!state.terminate).then_some(state)
    }

    /// Stops the program at the runtime error that ends this run, when the
    /// client turned the filter on: each frame the error left gets its
    /// bindings, matched by call depth.
    fn stop_at_error(&self, error: &bn_diag::Diagnostic, frames: &[DebugTrapFrame]) -> Running<'_> {
        {
            let stack = &mut *self.stack.lock();
            stack.waiting = None;
            for frame in stack.frame.iter_mut().chain(&mut stack.callers) {
                frame.view = frames
                    .iter()
                    .find(|kept| kept.depth == frame.depth)
                    .map(|kept| kept.view.clone());
            }
        }
        // Shown so while another run holds the program; nothing evaluates here.
        self.waited.set(true);
        let mut state = self.debuggee.session.0.lock().ok()?;
        self.stand(&mut state, Standing::Waiting);
        drop(state);
        let mut state = self.running(None)?;
        if !state.stop_on_runtime_error {
            return Some(state);
        }
        let description = headline(error, &self.debuggee.prepared);
        state.exception = Some((error.code.to_owned(), description));
        self.stop(state, "exception", None, None)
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
        if self.waited.replace(false) {
            // It is shown inside its call until the program goes on.
            let mut state = self.running(None)?;
            self.stand(&mut state, Standing::Moving);
        }
        let (before, line_changed, returned) = {
            let mut stack = self.stack.lock();
            let before = stack.frame.as_ref().map_or(0, |frame| frame.depth);
            let (line_changed, returned) = stack.advance(function, depth, span);
            (before, line_changed, returned)
        };
        self.held.set(false);
        let mut state = self.running(Some(pause))?;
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
                state = self.running(Some(pause))?;
            }
        }
        let at_entry = state.stop_on_entry && !state.started;
        let reason = if at_breakpoint {
            "breakpoint"
        } else if state.pause_requested {
            "pause"
        } else if at_entry {
            "entry"
        } else if !self.held.get() && self.ends_step(&state, before, depth, line_changed, span) {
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
        let waits = pause.may_wait();
        let Some(mut state) = self.come_to(function, depth, span, pause) else {
            return DebugDecision::Terminate;
        };
        if waits {
            self.stack.lock().waiting = Some(pause.bindings());
            self.stand(&mut state, Standing::Waiting);
            self.waited.set(true);
        }
        DebugDecision::Continue
    }

    fn fails(&self, error: &bn_diag::Diagnostic, frames: &[DebugTrapFrame]) {
        let watched = self.debuggee.session.0.lock();
        if watched.is_ok_and(|state| state.stop_on_runtime_error) {
            self.stop_at_error(error, frames);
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
            if self.number != START {
                thread_event(&mut state, "exited", self.number);
            }
            condvar.notify_all();
        }
    }
}
