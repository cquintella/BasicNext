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

/// One run of bytes written to one stream.
pub type Segment = (OutputStream, Vec<u8>);

/// The ordered output of one or more tasks, shared with their writers.
#[derive(Clone, Debug, Default)]
pub struct TaskOutput(Arc<Mutex<Vec<Segment>>>);

impl TaskOutput {
    /// Appends `bytes` to `stream`, joining the last part when it is the
    /// same stream.
    pub(crate) fn push(&self, stream: OutputStream, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut segments = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match segments.last_mut() {
            Some((last, text)) if *last == stream => text.extend_from_slice(bytes),
            _ => segments.push((stream, bytes.to_vec())),
        }
    }

    /// Appends every part of `other`, in order.
    pub(crate) fn extend(&self, other: Vec<Segment>) {
        for (stream, bytes) in other {
            self.push(stream, &bytes);
        }
    }

    /// The parts written so far, leaving none.
    pub(crate) fn take(&self) -> Vec<Segment> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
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
