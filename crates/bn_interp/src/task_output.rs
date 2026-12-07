// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What a task wrote, kept in order with the stream of each part, until the
//! caller forwards it (0.7.md, "Isolation and conformance"): `EPRINT` in a
//! task still follows what that task printed before it (console.md).

use std::cell::RefCell;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use bn_ir::OutputStream;
use bn_rt::output_tail::{OutputTail, TakenOutput};

/// The ordered output of one or more tasks, shared with their writers,
/// bounded to its last bytes ([`bn_rt::output_tail`]).
#[derive(Clone, Debug, Default)]
pub struct TaskOutput(Arc<Mutex<OutputTail>>);

impl TaskOutput {
    /// Appends `bytes` to `stream`.
    pub(crate) fn push(&self, stream: OutputStream, bytes: &[u8]) {
        self.lock().push(stream == OutputStream::Error, bytes);
    }

    /// Appends what another holder handed over, in order.
    pub(crate) fn extend(&self, taken: TakenOutput) {
        self.lock().append(taken);
    }

    /// What was written so far, leaving none.
    pub(crate) fn take(&self) -> TakenOutput {
        self.lock().take()
    }

    /// Whether no writer holds this output any more and nothing is left
    /// in it: a finished task's drained sink.
    pub(crate) fn is_released_and_empty(&self) -> bool {
        Arc::strong_count(&self.0) == 1 && self.lock().is_empty()
    }

    /// Appends `taken` to the current thread's task output; gives it back
    /// when this thread runs no task.
    pub(crate) fn extend_current(taken: TakenOutput) -> Result<(), TakenOutput> {
        let current = CURRENT.with(|current| current.borrow().clone());
        match current {
            Some(output) => {
                output.extend(taken);
                Ok(())
            }
            None => Err(taken),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OutputTail> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `run` with this output as the current thread's task output:
    /// `EPRINT` there joins it (see [`TaskOutput::push_to_current`]).
    pub(crate) fn capture<R>(&self, run: impl FnOnce() -> R) -> R {
        let previous = CURRENT.with(|current| current.replace(Some(self.clone())));
        let _restore = Restore(previous);
        run()
    }

    /// Appends `bytes` to `stream` of the current thread's task output, if
    /// any: whether there was one.
    pub(crate) fn push_to_current(stream: OutputStream, bytes: &[u8]) -> bool {
        CURRENT.with(|current| {
            current.borrow().as_ref().is_some_and(|output| {
                output.push(stream, bytes);
                true
            })
        })
    }

    /// A writer that appends to `stream`.
    pub(crate) fn writer(&self, stream: OutputStream) -> TaskOutputWriter {
        TaskOutputWriter {
            output: self.clone(),
            stream,
        }
    }
}

thread_local! {
    /// The output of the task this thread is running, if any.
    static CURRENT: RefCell<Option<TaskOutput>> = const { RefCell::new(None) };
}

/// Puts back the task output a [`TaskOutput::capture`] replaced, also when
/// the run unwinds.
struct Restore(Option<TaskOutput>);

impl Drop for Restore {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT.with(|current| current.replace(previous));
    }
}

/// Writes into a [`TaskOutput`] as one stream.
#[derive(Debug)]
pub struct TaskOutputWriter {
    output: TaskOutput,
    stream: OutputStream,
}

impl Write for TaskOutputWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.push(self.stream, bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "task_output_tests.rs"]
mod tests;
