// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Access-log sink and logger wiring for `BNWeb` under `bni`.

#![allow(clippy::wildcard_imports)]
use super::*;
use std::io::Write;

/// The logger id `value` holds, when it is this copy's log-library handle.
pub(super) fn logger_id(value: &Value) -> Option<u64> {
    match value {
        Value::LibraryHandle { provider, id, .. }
            if provider.as_ref() == bn_stdlib::log_library_name() =>
        {
            Some(*id)
        }
        _ => None,
    }
}

#[derive(Clone)]
pub(super) struct InterpLogSink {
    pub(super) host: HostEnv,
}

impl bn_core_log::LogSink for InterpLogSink {
    fn timestamp(&self) -> String {
        bn_rt::format_rfc3339(bn_rt::timestamp_ms())
    }
    fn console(&self, line: &str) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{line}")
    }
    fn flush_console(&self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
    fn open_append(&self, path: &std::path::Path) -> std::io::Result<Box<dyn std::io::Write>> {
        self.host
            .filesystem()
            .open(path, bn_rt::secure_fs::OpenMode::Append)
            .map(|file| -> Box<dyn std::io::Write> { Box::new(file) })
    }
}

#[derive(Clone)]
pub(super) struct InterpStaticFileOpener {
    pub(super) policy: bn_rt::FsPolicy,
}

impl bn_web::StaticFileOpener for InterpStaticFileOpener {
    fn read_file(
        &self,
        path: &std::path::Path,
        max_bytes: usize,
    ) -> Result<bn_web::StaticFileContent, bn_web::StaticFileError> {
        // The one static reader of both backends (`bn_rt::static_file`).
        bn_rt::static_file::read(&self.policy, path, max_bytes)
            .map(|file| bn_web::StaticFileContent {
                bytes: file.bytes,
                mtime_secs: file.mtime_secs,
            })
            .map_err(|error| match error {
                bn_rt::static_file::StaticReadError::NotFound => bn_web::StaticFileError::NotFound,
                bn_rt::static_file::StaticReadError::Forbidden => {
                    bn_web::StaticFileError::Forbidden
                }
                bn_rt::static_file::StaticReadError::TooLarge => bn_web::StaticFileError::TooLarge,
                bn_rt::static_file::StaticReadError::Io(message) => {
                    bn_web::StaticFileError::Io(message)
                }
            })
    }
}
