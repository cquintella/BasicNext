// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `PRINT` and `EPRINT` (language/0.7/console.md, "Stream macros"): one
//! line, the values separated by one space. `EPRINT` flushes what `PRINT`
//! wrote first and writes its line unbuffered to the host's error stream.

#![allow(clippy::wildcard_imports)]
use super::*;

impl Executor<'_, '_> {
    pub(super) fn print_line(
        &mut self,
        printed: &[ValueId],
        stream: bn_ir::OutputStream,
        values: &ValueSlots,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let mut line = String::new();
        for (index, printed) in printed.iter().enumerate() {
            if index > 0 {
                line.push(' ');
            }
            line.push_str(&render(value(values, *printed, span)?));
        }
        line.push('\n');
        let output_error = |error: std::io::Error| {
            runtime_error(
                bn_diag::DiagId::OUTPUT_ERROR,
                bn_rt::cannot_write_output(&error),
                span,
            )
        };
        match stream {
            bn_ir::OutputStream::Standard => {
                self.output
                    .write_all(line.as_bytes())
                    .map_err(output_error)?;
                self.output.flush().map_err(output_error)
            }
            // In a task, the line joins the task's ordered output.
            bn_ir::OutputStream::Error
                if crate::task_output::TaskOutput::push_to_current(
                    bn_ir::OutputStream::Error,
                    line.as_bytes(),
                ) =>
            {
                Ok(())
            }
            bn_ir::OutputStream::Error => {
                self.output.flush().map_err(output_error)?;
                self.host
                    .error_stream()
                    .write_line(&line)
                    .map_err(output_error)
            }
        }
    }
}
