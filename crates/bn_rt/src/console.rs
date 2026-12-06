// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::io::{self, IsTerminal, Write};

use crate::terminal::terminal_dimensions;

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
            Self::Unavailable(_) => "HOST_CAPABILITY_UNAVAILABLE",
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
            Self::Overflow => "result does not fit INTEGER".into(),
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

/// The descriptor of standard output.
const STANDARD_OUTPUT: libc::c_int = 1;
/// The descriptor of standard error.
const STANDARD_ERROR: libc::c_int = 2;

/// Starts an `EPRINT` line of a compiled program: flushes what `PRINT`
/// wrote, then points standard output at standard error, so the line is
/// written by the same code as a `PRINT` line. Returns the saved standard
/// output for [`bn_rt_eprint_end`], or `-1` when it cannot be saved; the
/// caller then writes nothing (a failed write is not reported, as for
/// `PRINT` in a compiled program). The caller holds the print lock.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted EPRINT; dup and dup2 have no safe API.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_eprint_begin() -> i32 {
    if libc_fflush().is_err() {
        return -1;
    }
    // SAFETY: `dup` takes a descriptor number and touches no memory of ours.
    let saved = unsafe { libc::dup(STANDARD_OUTPUT) };
    if saved < 0 {
        return -1;
    }
    // SAFETY: both are descriptor numbers; standard error stays open.
    if unsafe { libc::dup2(STANDARD_ERROR, STANDARD_OUTPUT) } < 0 {
        // SAFETY: `saved` is the descriptor `dup` returned above.
        unsafe { libc::close(saved) };
        return -1;
    }
    saved
}

/// Ends an `EPRINT` line: flushes it to standard error and points standard
/// output back at `saved`, the value [`bn_rt_eprint_begin`] returned.
#[allow(unsafe_code)] // C ABI export for LLVM-emitted EPRINT; dup2 and close have no safe API.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_eprint_end(saved: i32) {
    if saved < 0 {
        return;
    }
    let _ = libc_fflush();
    // SAFETY: `saved` is the descriptor `bn_rt_eprint_begin` returned; it
    // is restored on standard output and then closed once.
    unsafe {
        libc::dup2(saved, STANDARD_OUTPUT);
    }
    // SAFETY: as above; `saved` is not used again.
    unsafe {
        libc::close(saved);
    }
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
