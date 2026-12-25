// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where a program's `EPRINT` writes (language/0.7/console.md, "Stream
//! macros"): the process's standard error, or the stream a host gives in
//! its place (a session turn's `"stderr"`, the debugger's `stderr` output
//! events).

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

/// A shared error stream; clones write to the same place.
#[derive(Clone)]
pub struct ErrorStream(Arc<Mutex<Box<dyn Write + Send>>>);

impl ErrorStream {
    /// The process's standard error.
    #[must_use]
    pub fn standard() -> Self {
        Self::new(bn_rt::StandardStream::Error)
    }

    /// `writer` in place of standard error.
    #[must_use]
    pub fn new(writer: impl Write + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(Box::new(writer))))
    }

    /// Writes `text` whole and flushes it: `EPRINT` is unbuffered.
    ///
    /// # Errors
    ///
    /// The writer's error.
    pub fn write_line(&self, text: &str) -> io::Result<()> {
        self.write_bytes(text.as_bytes())
    }

    /// Writes `bytes` whole and flushes them.
    ///
    /// # Errors
    ///
    /// The writer's error.
    pub fn write_bytes(&self, bytes: &[u8]) -> io::Result<()> {
        let mut writer = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        writer.write_all(bytes)?;
        writer.flush()
    }
}

impl std::fmt::Debug for ErrorStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ErrorStream")
    }
}

impl super::HostEnv {
    /// `EPRINT` writes to `stream` instead of standard error.
    #[must_use]
    pub fn with_error_stream(mut self, stream: ErrorStream) -> Self {
        self.error_stream = stream;
        self
    }

    pub(crate) fn error_stream(&self) -> &ErrorStream {
        &self.error_stream
    }
}
