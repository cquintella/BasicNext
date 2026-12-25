// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A run-time diagnostic in a task or a library callback (0.7.md, "Isolation
//! and conformance"): it ends that run, is written to the run's standard error,
//! and names itself in the `Cause` its caller sees. A failure of the runtime
//! itself ends the program instead: the run leaves the diagnostic here, and the
//! program stops with it at the next block it executes. The process is not this
//! module's to end, for a session or an editor may run in it too.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bn_diag::{Catalog, Diagnostic};
use bn_ir::OutputStream;

use crate::task_output::TaskOutput;

/// The text of a diagnostic as the program's caller shows it: its first line,
/// then where it happened.
pub type DiagnosticText = Arc<dyn Fn(&Diagnostic) -> String + Send + Sync>;

/// Shared by a program and every run it starts.
#[derive(Clone)]
pub(crate) struct RunFailures {
    text: DiagnosticText,
    program: Arc<ProgramFailure>,
}

/// The failure of a run that ends the program.
#[derive(Default)]
struct ProgramFailure {
    raised: AtomicBool,
    diagnostic: Mutex<Option<Diagnostic>>,
}

impl Default for RunFailures {
    fn default() -> Self {
        Self {
            text: Arc::new(|diagnostic| diagnostic.headline(Catalog::embedded_global())),
            program: Arc::default(),
        }
    }
}

impl RunFailures {
    /// Ends a run with `diagnostic`, whose output is `output`; returns the
    /// `Cause` its caller sees.
    pub(crate) fn end_run(&self, diagnostic: Diagnostic, output: &TaskOutput) -> String {
        let text = (self.text)(&diagnostic);
        let cause = bn_rt::trap_abi::diagnostic_cause(&text);
        if bn_rt::trap_abi::ends_program(diagnostic.code) {
            let mut slot = self
                .program
                .diagnostic
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // The first one is the cause of any other.
            slot.get_or_insert(diagnostic);
            self.program.raised.store(true, Ordering::Release);
        } else {
            output.push(OutputStream::Error, format!("{text}\n").as_bytes());
        }
        cause
    }

    /// The failure of a run that ends the program, taken once.
    ///
    /// # Errors
    ///
    /// That failure.
    #[inline]
    pub(crate) fn check_program(&self) -> Result<(), Diagnostic> {
        if self.program.raised.load(Ordering::Relaxed) {
            self.take_program()
        } else {
            Ok(())
        }
    }

    #[cold]
    fn take_program(&self) -> Result<(), Diagnostic> {
        let mut slot = self
            .program
            .diagnostic
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.program.raised.store(false, Ordering::Release);
        slot.take().map_or(Ok(()), Err)
    }
}

impl crate::HostEnv {
    /// Shows a diagnostic that ends a task or a callback as `text` renders it;
    /// without one, by its first line.
    #[must_use]
    pub fn with_run_diagnostics(mut self, text: DiagnosticText) -> Self {
        self.run_failures.text = text;
        self
    }
}

impl crate::session::InteractiveSession {
    /// [`crate::HostEnv::with_run_diagnostics`] from the next turn on.
    pub fn show_run_diagnostics(&mut self, text: DiagnosticText) {
        self.host_env_mut().run_failures.text = text;
    }
}

#[cfg(test)]
#[path = "run_failure_tests.rs"]
mod tests;
