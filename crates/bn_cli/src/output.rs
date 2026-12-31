//! Common output helpers and exit-code classification: language errors exit
//! 1, tool/configuration errors exit 2.

use std::{
    fmt, fs,
    io::{self, IsTerminal},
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

/// Prints a pipeline-stage message to stderr when `verbosity >= level`.
pub fn log(verbosity: u8, level: u8, message: impl fmt::Display) {
    if verbosity >= level {
        eprintln!("[bn] {message}");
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
                eprintln!("error: cannot write {path}: {error}");
                tool_error()
            }
        };
    }
    print!("{output}");
    ExitCode::SUCCESS
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
