// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Console` — terminal control on the program's output stream, through
//! `bn_rt`'s console primitives (shared with native binaries).

use std::io::{IsTerminal, Write};

use bn_diag::Diagnostic;
use bn_source::Span;
use bn_value::{Value, shared_string};

use bn_interp::provider::{CoreContext, Provider};
use bn_interp::{
    integer_pub as integer, require_arity_pub as require_arity, runtime_error_pub as runtime_error,
    type_mismatch,
};
use bn_types::IntegerType;

pub(crate) const NAME: &str = "Console";

#[derive(Debug, Default)]
pub(crate) struct ConsoleProvider {
    session: bn_rt::ConsoleSession,
    restore_stdout: bool,
}

impl ConsoleProvider {
    pub(crate) fn with_restore_stdout(restore_stdout: bool) -> Self {
        Self {
            session: bn_rt::ConsoleSession::default(),
            restore_stdout,
        }
    }

    fn call_cls(
        &mut self,
        core: &mut dyn CoreContext,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if arguments.is_empty() {
            self.session
                .cls(core.output())
                .map_err(|error| console_runtime_error(&error, span))?;
        } else {
            require_arity_member("Cls", arguments, 1, span)?;
            let color = color_arg(&arguments[0], span)?;
            self.session
                .cls_color(core.output(), color)
                .map_err(|error| console_runtime_error(&error, span))?;
        }
        Ok(Value::Null)
    }

    fn call_print_at(
        &mut self,
        core: &mut dyn CoreContext,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if arguments.len() != 3 && arguments.len() != 4 {
            require_arity_member("PrintAt", arguments, 3, span)?;
        }
        let (column, _) = integer(&arguments[0], span)?;
        let (row, _) = integer(&arguments[1], span)?;
        let Value::String(text) = &arguments[2] else {
            return Err(type_mismatch(
                "STRING",
                "non-STRING value",
                "HOST.Console.PrintAt text",
                span,
            ));
        };
        let color = if arguments.len() == 4 {
            Some(color_arg(&arguments[3], span)?)
        } else {
            None
        };
        self.session
            .print_at(core.output(), column, row, text, color)
            .map_err(|error| console_runtime_error(&error, span))?;
        Ok(Value::Null)
    }

    fn call_read_at(&mut self, arguments: &[Value], span: Span) -> Result<Value, Diagnostic> {
        require_arity_member("ReadAt", arguments, 2, span)?;
        let (column, _) = integer(&arguments[0], span)?;
        let (row, _) = integer(&arguments[1], span)?;
        let ch = self
            .session
            .read_at(column, row)
            .map_err(|error| console_runtime_error(&error, span))?;
        Ok(Value::String(shared_string(ch)))
    }
}

fn require_arity_member(
    member: &str,
    arguments: &[Value],
    expected: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    if arguments.len() == expected {
        return Ok(());
    }
    let name = format!("HOST.Console.{member}");
    require_arity(&name, arguments, expected, span)
}

fn color_arg(value: &Value, span: Span) -> Result<u32, Diagnostic> {
    let (raw, _) = integer(value, span)?;
    match u32::try_from(raw) {
        Ok(color) if color <= bn_rt::MAX_RGB_COLOR => Ok(color),
        Ok(color) => Err(console_runtime_error(
            &bn_rt::ConsoleError::OutOfRange(color),
            span,
        )),
        Err(_) => Err(console_runtime_error(
            &bn_rt::ConsoleError::OutOfRange(u32::MAX),
            span,
        )),
    }
}

fn int_result(result: Result<i32, bn_rt::ConsoleError>, span: Span) -> Result<Value, Diagnostic> {
    match result {
        Ok(value) => Ok(Value::Integer(i128::from(value), IntegerType::Int32)),
        Err(error) => Err(console_runtime_error(&error, span)),
    }
}

impl Provider for ConsoleProvider {
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let arguments = &arguments;
        match member {
            "Cls" => self.call_cls(core, arguments, span),
            "Beep" => {
                require_arity_member(member, arguments, 0, span)?;
                let _ = core.output().flush();
                self.session
                    .beep(core.output())
                    .map_err(|error| console_runtime_error(&error, span))?;
                Ok(Value::Null)
            }
            "HideCursor" => {
                require_arity_member(member, arguments, 0, span)?;
                self.session
                    .hide_cursor(core.output())
                    .map_err(|error| console_runtime_error(&error, span))?;
                Ok(Value::Null)
            }
            "ShowCursor" => {
                require_arity_member(member, arguments, 0, span)?;
                self.session
                    .show_cursor(core.output())
                    .map_err(|error| console_runtime_error(&error, span))?;
                Ok(Value::Null)
            }
            "Flush" => {
                require_arity_member(member, arguments, 0, span)?;
                core.output().flush().map_err(|error| {
                    console_runtime_error(&bn_rt::ConsoleError::Output(error), span)
                })?;
                Ok(Value::Null)
            }
            "SetForeground" => {
                require_arity_member(member, arguments, 1, span)?;
                let color = color_arg(&arguments[0], span)?;
                self.session
                    .set_foreground(core.output(), color)
                    .map_err(|error| console_runtime_error(&error, span))?;
                Ok(Value::Null)
            }
            "PrintAt" => self.call_print_at(core, arguments, span),
            "ReadAt" => self.call_read_at(arguments, span),
            "NumCols" => {
                require_arity_member(member, arguments, 0, span)?;
                int_result(bn_rt::num_cols(), span)
            }
            "NumRows" => {
                require_arity_member(member, arguments, 0, span)?;
                int_result(bn_rt::num_rows(), span)
            }
            "NumColors" => {
                require_arity_member(member, arguments, 0, span)?;
                int_result(self.session.num_colors(), span)
            }
            _ => {
                let name = format!("HOST.Console.{member}");
                Err(runtime_error(
                    bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
                    bn_catalog::fill(
                        "modules",
                        "msg.host_function_unavailable",
                        &[("name", &name)],
                    ),
                    span,
                ))
            }
        }
    }

    fn close_all(&mut self) {
        if !self.restore_stdout {
            return;
        }
        let mut stdout = std::io::stdout();
        if self.session.needs_restore() && stdout.is_terminal() {
            let _ = self.session.restore(&mut stdout);
            let _ = stdout.flush();
        }
    }
}

/// The diagnostic of a console failure, from the record the native runtime
/// prints too (`ConsoleError::failure`), so both backends show one text.
fn console_runtime_error(error: &bn_rt::ConsoleError, span: Span) -> Diagnostic {
    let failure = error.failure();
    let id = bn_diag::DiagId::from_code(failure.code).expect("console failure code is registered");
    Diagnostic::structured(
        id,
        failure
            .facts
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.into()))
            .collect(),
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("console failure facts match the identity schema")
}

#[cfg(test)]
#[path = "console_tests.rs"]
mod tests;
