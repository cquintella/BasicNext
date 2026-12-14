// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::io::{self, IsTerminal, Write};
use std::sync::{Mutex, PoisonError};

use crate::terminal::terminal_dimensions;
use bn_core_text::output_tail::OutputTail;

const CLS: &str = "\x1b[2J\x1b[H";
const BEEP: &str = "\x07";

/// Console provider failure, with the same codes/messages as `bni run`.
#[derive(Debug)]
pub enum ConsoleError {
    Unavailable(&'static str),
    /// `PrintAt` outside the window (1-based position; window size).
    OutOfBounds {
        column: i128,
        row: i128,
        columns: i128,
        rows: i128,
    },
    Output(io::Error),
    Overflow,
}

impl ConsoleError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE,
            Self::OutOfBounds { .. } => "INDEX_OUT_OF_BOUNDS",
            Self::Output(_) => "OUTPUT_ERROR",
            Self::Overflow => "NUMERIC_OVERFLOW",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable(message) => (*message).into(),
            Self::OutOfBounds { .. } => "console coordinate is outside the window".into(),
            Self::Output(error) => error.to_string(),
            Self::Overflow => bn_catalog::text("frontend", "msg.result_overflows_integer").into(),
        }
    }
}

impl ConsoleError {
    /// The failure with its identity's facts, for both backends (`bni`
    /// builds its diagnostic from it; natively the call site prints it).
    #[must_use]
    pub fn failure(&self) -> crate::RuntimeFailure {
        let facts = match self {
            Self::Unavailable(detail) => vec![("detail", (*detail).to_owned())],
            Self::OutOfBounds {
                column,
                row,
                columns,
                rows,
            } => vec![
                ("index", format!("({column}, {row})")),
                ("bound", format!("{columns} columns by {rows} rows")),
                ("context", "the console window".to_owned()),
            ],
            Self::Output(error) => vec![("message", cannot_write_output(error))],
            Self::Overflow => vec![(
                "operation",
                "converting the window size to INTEGER".to_owned(),
            )],
        };
        crate::RuntimeFailure {
            code: self.code(),
            facts,
        }
    }
}

/// Format an input read error consistently across backends (`INPUT_ERROR`).
#[must_use]
pub fn cannot_read_input(error: &impl std::fmt::Display) -> String {
    bn_catalog::fill("console", "input.cannot_read", &[("error", error)])
}

/// Format an output write error consistently across backends.
#[must_use]
pub fn cannot_write_output(error: &impl std::fmt::Display) -> String {
    format!("cannot write output: {error}")
}

/// Write the CLS sequence (`ESC[2J ESC[H`).
///
/// # Errors
///
/// Returns [`ConsoleError::Output`] when the writer fails.
pub fn cls(out: &mut dyn Write) -> Result<(), ConsoleError> {
    write!(out, "{CLS}").map_err(ConsoleError::Output)?;
    out.flush().map_err(ConsoleError::Output)
}

/// Write the BEL character.
///
/// # Errors
///
/// Returns [`ConsoleError::Output`] when the writer fails.
pub fn beep(out: &mut dyn Write) -> Result<(), ConsoleError> {
    write!(out, "{BEEP}").map_err(ConsoleError::Output)?;
    out.flush().map_err(ConsoleError::Output)
}

/// Positioned write; requires a TTY and in-window coordinates.
///
/// # Errors
///
/// Returns a TTY/bounds/output error matching the interpreter.
pub fn print_at(
    out: &mut dyn Write,
    column: i128,
    row: i128,
    text: &str,
) -> Result<(), ConsoleError> {
    require_tty("PrintAt requires a TTY")?;
    let (cols, rows) = dimensions()?;
    let width = i128::try_from(text.chars().count()).unwrap_or(i128::MAX);
    if column < 1 || row < 1 || row > rows || column > cols || width > cols - column + 1 {
        return Err(ConsoleError::OutOfBounds {
            column,
            row,
            columns: cols,
            rows,
        });
    }
    write!(out, "\x1b[{row};{column}H{text}").map_err(ConsoleError::Output)?;
    out.flush().map_err(ConsoleError::Output)
}

/// Terminal width in columns.
///
/// # Errors
///
/// Returns a TTY or overflow error matching the interpreter.
pub fn num_cols() -> Result<i32, ConsoleError> {
    require_tty("window size requires a TTY")?;
    let (cols, _) = dimensions()?;
    i32::try_from(cols).map_err(|_| ConsoleError::Overflow)
}

/// Terminal height in rows.
///
/// # Errors
///
/// Returns a TTY or overflow error matching the interpreter.
pub fn num_rows() -> Result<i32, ConsoleError> {
    require_tty("window size requires a TTY")?;
    let (_, rows) = dimensions()?;
    i32::try_from(rows).map_err(|_| ConsoleError::Overflow)
}

fn require_tty(message: &'static str) -> Result<(), ConsoleError> {
    if io::stdout().is_terminal() {
        Ok(())
    } else {
        Err(ConsoleError::Unavailable(message))
    }
}

fn dimensions() -> Result<(i128, i128), ConsoleError> {
    terminal_dimensions().ok_or(ConsoleError::Unavailable(
        "terminal dimensions are unavailable",
    ))
}

/// Flushes every open output stream of the C library.
///
/// # Errors
///
/// The operating-system error of `fflush`.
#[allow(unsafe_code)] // C ABI: flush libc stdout so PRINT and Console share order.
pub fn libc_fflush() -> io::Result<()> {
    // A null stream flushes all open output streams and avoids platform-specific
    // `stdout` symbols (`__stdoutp` on Darwin, unavailable on some libc targets).
    // SAFETY: fflush of a null stream flushes the C library's open output streams.
    let rc = unsafe { libc::fflush(std::ptr::null_mut()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Writes `buf` to the standard output after flushing the C library's
/// streams, so it lands after what `printf` already wrote.
///
/// # Errors
///
/// The operating-system error of `write`.
#[allow(unsafe_code)] // C ABI: write(1) after flushing libc stdout used by LLVM printf.
pub fn libc_write_stdout(buf: &[u8]) -> io::Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    // A task's output goes to its caller (0.7.md, "Isolation and conformance").
    if to_task(false, buf) {
        return Ok(());
    }
    libc_fflush()?;
    let mut written = 0;
    while written < buf.len() {
        // Unix: STDOUT_FILENO + size_t count. Windows CRT: fd 1 + c_uint count.
        #[cfg(any(unix, target_os = "wasi"))]
        // SAFETY: the slice is borrowed for this call; fflush of a null stream flushes the C library's open output streams.
        let next = unsafe {
            libc::write(
                libc::STDOUT_FILENO,
                buf[written..].as_ptr().cast(),
                buf.len() - written,
            )
        };
        #[cfg(windows)]
        // SAFETY: the slice is borrowed for this call; fflush of a null stream flushes the C library's open output streams.
        let next = unsafe {
            let remaining = buf.len() - written;
            let chunk = u32::try_from(remaining).unwrap_or(u32::MAX);
            libc::write(1, buf[written..].as_ptr().cast(), chunk)
        };
        #[cfg(not(any(unix, windows, target_os = "wasi")))]
        compile_error!(concat!(
            "libc_write_stdout",
            " requires ",
            "unix",
            ", ",
            "windows",
            ", or ",
            "wasi"
        ));
        if next <= 0 {
            return Err(if next < 0 {
                io::Error::last_os_error()
            } else {
                io::Error::other("write to stdout returned 0")
            });
        }
        written += usize::try_from(next).unwrap_or(0);
    }
    Ok(())
}

/// The stream code of an `EPRINT` line (`bn_rt_print_begin`); `0` is `PRINT`.
const LINE_TO_STANDARD_ERROR: i32 = 1;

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
fn to_task(error: bool, bytes: &[u8]) -> bool {
    // After thread-local teardown (an exit handler) no task runs here.
    TASK.try_with(|task| {
        task.borrow_mut()
            .as_mut()
            .map(|output| output.push(error, bytes))
            .is_some()
    })
    .unwrap_or(false)
}

/// Puts back the task output a [`run_task_capturing`] replaced, also when
/// the job unwinds, and hands the job's output to [`FINISHED`].
struct TaskOutputScope(Option<OutputTail>);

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
    let _scope = TaskOutputScope(TASK.with(|task| task.replace(Some(OutputTail::new()))));
    job();
}

/// Forwards what finished tasks wrote when the process exits, so output no
/// `AWAIT` forwarded is not lost; registered at the first task.
#[allow(unsafe_code, reason = "registers an exit handler; no safe API")]
pub(crate) fn forward_task_output_at_exit() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: the handler is a plain `extern "C" fn` with no arguments
        // that lives for the whole process.
        unsafe { libc::atexit(forward_task_output_on_exit) };
    });
}

extern "C" fn forward_task_output_on_exit() {
    forward_task_output();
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
fn write_standard_error(bytes: &[u8]) -> io::Result<()> {
    libc_fflush()?;
    let mut error = io::stderr().lock();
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

/// Opens a `PRINT` line (`stream` 0) or an `EPRINT` line (`stream` 1) of a
/// compiled program; the print helpers add to it until [`bn_rt_print_end`].
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT and EPRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_begin(stream: i32) {
    let _ = LINE.try_with(|line| line.replace(Some((stream, Vec::new()))));
}

/// Adds a NUL-terminated text to the open line.
#[allow(unsafe_code)] // C ABI export: reads a NUL-terminated string from LLVM code.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_cstr(text: *const c_char) {
    if text.is_null() {
        return;
    }
    // SAFETY: the caller passes a NUL-terminated string that outlives the call.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let _ = write_print_bytes(bytes);
}

/// Adds a signed integer, in decimal, to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_int(value: i64) {
    let _ = write_print_bytes(value.to_string().as_bytes());
}

/// Adds an unsigned integer, in decimal, to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_uint(value: u64) {
    let _ = write_print_bytes(value.to_string().as_bytes());
}

/// Adds one byte (a separator, a bracket, the newline) to the open line.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_byte(byte: i32) {
    if let Ok(byte) = u8::try_from(byte) {
        let _ = write_print_bytes(&[byte]);
    }
}

/// Ends the open line and writes it: in a task, to the task's output; an
/// `EPRINT` line to standard error after flushing standard output; a
/// `PRINT` line to `stdout`, the C library's standard output stream, so it
/// keeps that stream's buffering. A failed write is not reported, as for
/// `PRINT` in a compiled program.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted PRINT; fwrite has no safe API.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_print_end(stdout: *mut libc::FILE) {
    let Some((stream, bytes)) = LINE.try_with(RefCell::take).ok().flatten() else {
        return;
    };
    let error = stream == LINE_TO_STANDARD_ERROR;
    if to_task(error, &bytes) {
        return;
    }
    if error {
        let _ = write_standard_error(&bytes);
    } else if stdout.is_null() {
        let _ = libc_write_stdout(&bytes);
    } else {
        // SAFETY: `bytes` is borrowed for the call and `stdout` is the C
        // library's standard output stream the caller loaded.
        unsafe {
            libc::fwrite(bytes.as_ptr().cast(), 1, bytes.len(), stdout);
        }
    }
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
