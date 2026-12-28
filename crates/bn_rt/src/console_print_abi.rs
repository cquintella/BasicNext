// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Safe task-output capture and `PRINT`/`EPRINT` line buffering backing the
//! `bn_rt` console C ABI exports.

use std::cell::RefCell;
use std::io::{self, Write};
use std::sync::{Mutex, PoisonError};

use bn_core_text::output_tail::OutputTail;

use super::{
    StandardStream, flush_process_console, forward_task_output_at_exit, libc_fflush,
    libc_write_stdout,
};

thread_local! {
    /// The `PRINT`/`EPRINT` line this thread is rendering: its stream code
    /// and its text so far.
    static LINE: RefCell<Option<(i32, Vec<u8>)>> = const { RefCell::new(None) };
    /// The output of the task this thread runs, kept in order until the
    /// caller forwards it.
    static TASK: RefCell<Option<OutputTail>> = const { RefCell::new(None) };
}

/// What finished tasks wrote, forwarded by the next `AWAIT`.
static FINISHED: Mutex<OutputTail> = Mutex::new(OutputTail::new());

/// Appends `bytes` to the output of the task this thread runs: whether it
/// runs one.
pub(super) fn to_task(error: bool, bytes: &[u8]) -> bool {
    // After thread-local teardown (an exit handler) no task runs here.
    TASK.try_with(|task| {
        task.try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.as_mut().map(|output| output.push(error, bytes)))
            .is_some()
    })
    .unwrap_or(false)
}

/// Writes a diagnostic to the standard error of the task this thread runs, or
/// to the program's in a callback, whose output is not held.
pub(crate) fn write_task_error(bytes: &[u8]) {
    if !to_task(true, bytes) {
        let _ = write_standard_error(bytes);
    }
}

/// Keeps the output of the task this thread runs from [`Self::enter`] until
/// it is dropped: it then puts back the output it replaced, also when the
/// task unwinds, and hands the task's output to [`FINISHED`].
pub(crate) struct TaskOutputScope(Option<OutputTail>);

impl TaskOutputScope {
    pub(crate) fn enter() -> Self {
        forward_task_output_at_exit();
        Self(TASK.with(|task| task.replace(Some(OutputTail::new()))))
    }
}

impl Drop for TaskOutputScope {
    fn drop(&mut self) {
        let previous = self.0.take();
        let mut written = TASK.with(|task| task.replace(previous)).unwrap_or_default();
        FINISHED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(written.take());
    }
}

/// Runs a task job on this thread with its output kept for its caller
/// (0.7.md, "Isolation and conformance"): what it prints and writes to the
/// console reaches the process streams at the caller's next `AWAIT`, in the
/// task's order.
pub(crate) fn run_task_capturing(job: impl FnOnce()) {
    let _scope = TaskOutputScope::enter();
    job();
}

/// Writes what finished tasks wrote, each part to its stream in order;
/// standard output is flushed before a standard-error part (console.md).
/// In a task, the parts join that task's own output.
pub(crate) fn forward_task_output() {
    let finished = FINISHED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    // In a task, the parts and the count of dropped lines join its output.
    let in_task = TASK
        .try_with(|task| task.borrow().is_some())
        .unwrap_or(false);
    if in_task {
        TASK.with(|task| {
            if let Some(output) = task.borrow_mut().as_mut() {
                output.append(finished);
            }
        });
        return;
    }
    if let Some(notice) = finished.dropped_notice() {
        let _ = write_standard_error(notice.as_bytes());
    }
    for (error, bytes) in finished.parts {
        let _ = if error {
            write_standard_error(&bytes)
        } else {
            libc_write_stdout(&bytes)
        };
    }
}

/// Flushes standard output, then writes `bytes` whole to standard error.
pub(super) fn write_standard_error(bytes: &[u8]) -> io::Result<()> {
    let _ = flush_process_console();
    libc_fflush()?;
    let mut error = StandardStream::Error;
    error.write_all(bytes)?;
    error.flush()
}

/// Text a print helper produced: part of the open `PRINT`/`EPRINT` line,
/// or, outside one, standard output.
///
/// # Errors
///
/// The operating-system error of the write.
pub fn write_print_bytes(bytes: &[u8]) -> io::Result<()> {
    let appended = LINE
        .try_with(|line| {
            line.borrow_mut()
                .as_mut()
                .map(|(_, text)| text.extend_from_slice(bytes))
                .is_some()
        })
        .unwrap_or(false);
    if appended {
        Ok(())
    } else {
        libc_write_stdout(bytes)
    }
}

/// Starts buffering a `PRINT`/`EPRINT` line for the current thread.
pub(super) fn begin_print_line(stream: i32) {
    let _ = LINE.try_with(|line| line.replace(Some((stream, Vec::new()))));
}

/// Takes the buffered `PRINT`/`EPRINT` line for the current thread, if any.
pub(super) fn take_print_line() -> Option<(i32, Vec<u8>)> {
    LINE.try_with(RefCell::take).ok().flatten()
}
