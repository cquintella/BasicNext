//! Common output helpers and exit-code classification: language errors exit
//! 1, tool/configuration errors exit 2.

use std::{
    fmt, fs,
    io::{self, IsTerminal, Write as _},
    process::ExitCode,
};

use bn_frontend::token::Token;

use crate::options::Color;

/// The exit status of a program or configuration that is invalid in the
/// language's terms.
pub const LANGUAGE_ERROR_STATUS: u8 = 1;

/// The exit status of a failure of the toolchain, an external tool, or the
/// command line.
pub const TOOL_ERROR_STATUS: u8 = 2;

/// The descriptor of standard output.
const STANDARD_OUTPUT: i32 = 1;

/// The program or its configuration is invalid in the language's terms.
#[must_use]
pub fn language_error() -> ExitCode {
    ExitCode::from(LANGUAGE_ERROR_STATUS)
}

/// The toolchain, an external tool, or the command line failed.
#[must_use]
pub fn tool_error() -> ExitCode {
    ExitCode::from(TOOL_ERROR_STATUS)
}

/// The exit status of a run that stopped with the error `code`: a denied
/// execution policy and a refused library are failures of the tool, any other
/// error one of the program.
#[must_use]
pub fn runtime_error_status(code: &str) -> u8 {
    let refused = [
        bn_diag::DiagId::EXECUTION_POLICY_DENIED,
        bn_diag::DiagId::LIBRARY_LOAD_REFUSED,
    ];
    if refused.iter().any(|refusal| refusal.code() == code) {
        TOOL_ERROR_STATUS
    } else {
        LANGUAGE_ERROR_STATUS
    }
}

#[must_use]
pub(crate) fn color_enabled(color: Color) -> bool {
    matches!(color, Color::Always) || (matches!(color, Color::Auto) && io::stdout().is_terminal())
}

#[must_use]
pub(crate) fn colorize(text: &str, color: Color) -> String {
    if color_enabled(color) {
        format!("\x1b[32m{text}\x1b[0m")
    } else {
        text.into()
    }
}

/// Writes a diagnostic line to standard error. Nobody may be reading it, and
/// the exit status tells the outcome, so a failed write is not an error.
#[macro_export]
macro_rules! error_line {
    ($($argument:tt)*) => {
        $crate::output::write_error(&format!($($argument)*), true)
    };
}

/// Writes a line that the command was asked for to standard output
/// ([`output::write_output`]($crate::output::write_output)).
#[macro_export]
macro_rules! output_line {
    ($($argument:tt)*) => {
        $crate::output::write_output(&(format!($($argument)*) + "\n"))
    };
}

/// Writes `text` to standard error, and a line end when `ends_line`; a failed
/// write is ignored ([`error_line!`]).
pub fn write_error(text: &str, ends_line: bool) {
    let end = if ends_line { "\n" } else { "" };
    let mut stream = io::stderr().lock();
    let _ = write!(stream, "{text}{end}").and_then(|()| stream.flush());
}

/// Writes `text`, the output the command was asked for, to standard output.
/// When it cannot be written the command has failed: the process ends with
/// [`TOOL_ERROR_STATUS`].
pub fn write_output(text: &str) {
    write_output_bytes(text.as_bytes());
}

#[expect(
    clippy::exit,
    reason = "a command whose output is lost has nothing left to do"
)]
fn write_output_bytes(bytes: &[u8]) {
    let mut stream = io::stdout().lock();
    let written = bn_os_process::standard_stream::check_open(STANDARD_OUTPUT)
        .and_then(|()| stream.write_all(bytes))
        .and_then(|()| stream.flush());
    if let Err(error) = written {
        error_line!(
            "{}",
            bn_catalog::fill("cli", "msg.output_failed", &[("error", &error)])
        );
        std::process::exit(i32::from(TOOL_ERROR_STATUS));
    }
}

/// Standard output as a [`Write`](io::Write) for output the command was asked
/// for: a write that fails ends the process, as in [`write_output`].
#[derive(Clone, Copy, Debug)]
pub struct RequestedOutput;

impl io::Write for RequestedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        write_output_bytes(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Prints a pipeline-stage message to stderr when `verbosity >= level`.
pub fn log(verbosity: u8, level: u8, message: impl fmt::Display) {
    if verbosity >= level {
        crate::error_line!("[bn] {message}");
    }
}

#[must_use]
pub fn module_index(id: u32) -> usize {
    usize::try_from(id).unwrap_or(usize::MAX)
}

#[must_use]
pub fn tokens_text(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| {
            format!(
                "{}:{}:{} {:?}",
                token.span.start().line,
                token.span.start().column,
                token.span.end().column,
                token.kind
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Writes an emitted artifact to `path`, or to stdout when `path` is `None`.
#[must_use]
pub fn emit_output(output: String, path: Option<&str>) -> ExitCode {
    if let Some(path) = path {
        return match fs::write(path, output) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                crate::error_line!("error: cannot write {path}: {error}");
                tool_error()
            }
        };
    }
    write_output(&output);
    ExitCode::SUCCESS
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
