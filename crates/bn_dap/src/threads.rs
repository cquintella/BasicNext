// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What each thread of the debugger shows while the program is stopped: its
//! stack, where it stands, and the numbers the client knows its frames and
//! variables by (ide-tooling.md, "Threads").

use super::views::MessageList;
use super::{DebugFrame, SessionState, SharedSession};
use bn_interp::{KeptBindings, KeptView};
use bn_limits::debug::THREAD_STOP_MILLISECONDS;
use bn_source::Span;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The number of the run of `Start`.
pub(super) const START: u64 = 1;
const START_NAME: &str = "Start";

/// The functions a run is in, the innermost in `frame`.
#[derive(Debug, Default)]
pub(super) struct Stack {
    pub(super) frame: Option<DebugFrame>,
    pub(super) callers: Vec<DebugFrame>,
    /// The bindings of `frame` when the run began an instruction that may wait.
    pub(super) waiting: Option<KeptBindings>,
}

impl Stack {
    /// Moves to the statement the run comes to and tells whether that is a new
    /// line, depth or function, and whether a call only came back to the line
    /// that made it. The frame is updated in place: the name is copied only
    /// when the function changes, the bindings only when the program stops.
    pub(super) fn advance(&mut self, function: &str, depth: usize, span: Span) -> (bool, bool) {
        self.waiting = None;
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

    /// Shows the bindings kept for a run that waits.
    fn show_waiting(&mut self) {
        if let (Some(frame), Some(kept)) = (self.frame.as_mut(), self.waiting.take()) {
            frame.view = Some(KeptView {
                variables: kept,
                arc: Vec::new(),
            });
        }
    }

    /// Exchanges this stack with the one of the run the program stopped in.
    pub(super) const fn exchange(&mut self, state: &mut SessionState) {
        std::mem::swap(&mut self.frame, &mut state.frame);
        std::mem::swap(&mut self.callers, &mut state.callers);
    }
}

/// The frames of a stack, the innermost first.
pub(super) fn innermost_first<'a>(
    frame: Option<&'a DebugFrame>,
    callers: &'a [DebugFrame],
) -> impl Iterator<Item = &'a DebugFrame> {
    frame.into_iter().chain(callers.iter().rev())
}

pub(super) fn line_of(span: Span) -> u64 {
    u64::try_from(span.start().line).unwrap_or(u64::MAX)
}

/// The stack of one run, which its own thread writes and the thread that
/// answers the client reads. The session's lock is taken first, never after.
#[derive(Clone, Debug, Default)]
pub(super) struct SharedStack(Arc<Mutex<Stack>>);

impl SharedStack {
    pub(super) fn lock(&self) -> MutexGuard<'_, Stack> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Standing {
    /// On its way to its next statement.
    #[default]
    Moving,
    /// Inside an instruction that may wait.
    Waiting,
    /// Stopped before a statement, with the program.
    Stopped,
}

/// One live run.
#[derive(Debug, Default)]
pub(super) struct Thread {
    name: String,
    stack: SharedStack,
    pub(super) standing: Standing,
}

impl Thread {
    pub(super) const fn new(name: String, stack: SharedStack) -> Self {
        Self {
            name,
            stack,
            standing: Standing::Moving,
        }
    }
}

/// The live threads, as many as one message holds.
pub(super) fn threads_response(session: &SharedSession) -> Value {
    let mut threads = MessageList::default();
    threads.push(json!({"id": START, "name": START_NAME}));
    if let Ok(state) = session.0.lock() {
        for (number, thread) in state.runs.iter().filter(|(number, _)| **number != START) {
            if !threads.push(json!({"id": number, "name": thread.name})) {
                break;
            }
        }
    }
    json!({"threads": threads.into_values()})
}

/// The numbers a client knows the frames and variables of the other threads by,
/// until the program goes on. The run the program stopped in has the first
/// ones: 1 is its innermost frame.
#[derive(Debug, Default)]
pub(super) struct Numbers {
    /// The threads the client asked for and how many frames each had, by the
    /// number of its innermost frame.
    first: BTreeMap<u64, (u64, usize)>,
    /// The last number given.
    last: u64,
    /// The frames whose variables the client asked for.
    scopes: Vec<u64>,
}

impl Numbers {
    /// The number of the innermost frame of `thread`, which has `depth` frames;
    /// the run the program stopped in has `taken`. A thread read before it stood
    /// still may have another depth now: it gets other numbers, and those it had
    /// name no frame.
    fn innermost(&mut self, thread: u64, depth: usize, taken: usize) -> u64 {
        let known = self.first.iter().find(|(_, (known, _))| *known == thread);
        if let Some((&number, &(_, frames))) = known {
            if frames == depth {
                return number;
            }
            self.first.remove(&number);
        }
        let number = self.last.max(count(taken)) + 1;
        self.first.insert(number, (thread, depth));
        self.last = number + count(depth).saturating_sub(1);
        number
    }

    /// The thread of frame `number`, and how many calls out the frame is;
    /// `None` for a number of no other thread.
    pub(super) fn thread_of(&self, number: u64) -> Option<(u64, usize)> {
        let (first, (thread, depth)) = self.first.range(..=number).next_back()?;
        let index = usize::try_from(number - first).ok()?;
        (index < *depth).then_some((*thread, index))
    }

    /// The place of frame `number` among those whose variables the client
    /// asked for, when it is below `limit`.
    pub(super) fn scope_of(&mut self, number: u64, limit: u64) -> Option<u64> {
        let known = self.scopes.iter().position(|scope| *scope == number);
        let place = count(known.unwrap_or(self.scopes.len()));
        if known.is_none() {
            if place >= limit {
                return None;
            }
            self.scopes.push(number);
        }
        Some(place)
    }

    /// The frame [`Self::scope_of`] gave `place` to.
    pub(super) fn frame_of(&self, place: u64) -> Option<u64> {
        self.scopes.get(usize::try_from(place).ok()?).copied()
    }
}

fn count(frames: usize) -> u64 {
    u64::try_from(frames).unwrap_or(u64::MAX)
}

impl SessionState {
    /// The run the program stopped in last.
    pub(super) fn stopped_thread(&self) -> u64 {
        self.stopped.unwrap_or(START)
    }

    /// Stops the program in `thread` and tells the client `reason` and, for a
    /// condition that failed, `why`.
    pub(super) fn stop_in(&mut self, thread: u64, reason: &str, why: Option<String>) {
        self.stopped = Some(thread);
        self.numbers = Numbers::default();
        self.started = true;
        self.step = None;
        self.pause_requested = false;
        self.paused = true;
        let mut body = json!({
            "reason": reason, "threadId": thread, "allThreadsStopped": true
        });
        if let Some(why) = why {
            body["text"] = json!(why);
        }
        self.events
            .push(json!({"type": "event", "event": "stopped", "body": body}));
    }

    /// Stops the program for a pause no thread would come to: each one waits,
    /// and stays at its wait. The first thread is the one it stops in.
    pub(super) fn pause_waiting(&mut self) {
        let waits = |thread: &Thread| thread.standing == Standing::Waiting;
        if self.pause_requested
            && !self.paused
            && !self.terminate
            && self.frame.is_none()
            && self.runs.values().all(waits)
            && let Some(&first) = self.runs.keys().next()
        {
            self.stop_in(first, "pause", None);
        }
    }

    /// Whether the session has the stack of `thread`: it stopped the program
    /// before a statement, not at a wait.
    fn holds(&self, thread: u64) -> bool {
        thread == self.stopped_thread() && self.frame.is_some()
    }

    /// What `read` finds in frame `number`, `None` when there is no such frame.
    pub(super) fn read_frame<R>(
        &self,
        number: u64,
        read: impl FnOnce(&DebugFrame, Standing) -> R,
    ) -> Option<R> {
        if let Some((thread, index)) = self.numbers.thread_of(number) {
            let thread = self.runs.get(&thread)?;
            let stack = thread.stack.lock();
            let mut frames = innermost_first(stack.frame.as_ref(), &stack.callers);
            return frames.nth(index).map(|frame| read(frame, thread.standing));
        }
        let index = usize::try_from(number.checked_sub(1)?).ok()?;
        innermost_first(self.frame.as_ref(), &self.callers)
            .nth(index)
            .map(|frame| read(frame, Standing::Stopped))
    }

    /// What `read` finds in the innermost frame of `thread`, `None` when it is
    /// in no function.
    pub(super) fn read_top<R>(
        &self,
        thread: u64,
        read: impl FnOnce(&DebugFrame) -> R,
    ) -> Option<R> {
        if self.holds(thread) {
            return self.frame.as_ref().map(read);
        }
        self.runs
            .get(&thread)?
            .stack
            .lock()
            .frame
            .as_ref()
            .map(read)
    }

    /// What `read` makes of the frames of `thread`, the innermost first, and
    /// of the number of the first one.
    pub(super) fn read_stack<R>(
        &mut self,
        thread: u64,
        read: impl FnOnce(&Self, &mut dyn Iterator<Item = &DebugFrame>, usize, u64) -> R,
    ) -> Option<R> {
        let taken = usize::from(self.frame.is_some()) + self.callers.len();
        if self.holds(thread) {
            let mut frames = innermost_first(self.frame.as_ref(), &self.callers);
            return Some(read(self, &mut frames, taken, 1));
        }
        let shared = self.runs.get(&thread)?.stack.clone();
        let mut stack = shared.lock();
        stack.show_waiting();
        let depth = usize::from(stack.frame.is_some()) + stack.callers.len();
        // 1 stays the frame the program stopped in, also when it has none.
        let first = self.numbers.innermost(thread, depth, taken.max(1));
        let mut frames = innermost_first(stack.frame.as_ref(), &stack.callers);
        Some(read(self, &mut frames, depth, first))
    }
}

/// The session of a stopped program, once `thread` stands still: it comes to
/// its next statement, or was inside a call that may wait. One that does
/// neither in time is read as it is.
pub(super) fn still(session: &SharedSession, thread: u64) -> Option<MutexGuard<'_, SessionState>> {
    let (lock, condvar) = &**session;
    let limit = Duration::from_millis(THREAD_STOP_MILLISECONDS);
    let (state, _) = condvar
        .wait_timeout_while(lock.lock().ok()?, limit, |state| {
            let moving = |thread: &Thread| thread.standing == Standing::Moving;
            state.paused
                && !state.terminate
                && thread != state.stopped_thread()
                && state.runs.get(&thread).is_some_and(moving)
        })
        .ok()?;
    state.paused.then_some(state)
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
