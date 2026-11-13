// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The host a log export calls through the context it received.
//! The compiled program's context lives in the runtime.

use std::ffi::c_void;
use std::io::{self, Write};
use std::path::Path;

use bn_abi::{BN_OK, bn_ctx, bn_host_v1};
use bn_core_log::LogSink;
use bn_core_log::catalog;

/// One call's host table, copied so the sink does not borrow the context.
pub(super) struct HostSink {
    host: bn_host_v1,
    host_context: *mut c_void,
}

/// The sink of `ctx`, or `None` when the context or its host is null.
#[allow(
    unsafe_code,
    reason = "reads the context the host passed for this call"
)]
pub(super) fn sink(ctx: *const bn_ctx) -> Option<HostSink> {
    if ctx.is_null() {
        return None;
    }
    // SAFETY: `ctx` is non-null and the caller keeps it alive for this call.
    let host = unsafe { (*ctx).host };
    if host.is_null() {
        return None;
    }
    // SAFETY: `host` is non-null and points at a `bn_host_v1` of this version.
    let host = unsafe { *host };
    // SAFETY: `ctx` is non-null, as checked above.
    let host_context = unsafe { (*ctx).host_context };
    Some(HostSink { host, host_context })
}

fn granted(sink: &HostSink, name: &str) -> bool {
    let Ok(capability) = std::ffi::CString::new(name) else {
        return false;
    };
    (sink.host.allows)(sink.host_context, capability.as_ptr()) == BN_OK
}

fn console_bytes(sink: &HostSink, bytes: &[u8]) -> io::Result<()> {
    let Ok(length) = i64::try_from(bytes.len()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let status = (sink.host.console_write)(sink.host_context, bytes.as_ptr(), length);
    if status == BN_OK {
        Ok(())
    } else {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

struct HostFile {
    host: bn_host_v1,
    host_context: *mut c_void,
    file: u64,
}

impl Write for HostFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Ok(length) = i64::try_from(buffer.len()) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let status = (self.host.file_write)(self.host_context, self.file, buffer.as_ptr(), length);
        if status == BN_OK {
            Ok(buffer.len())
        } else {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for HostFile {
    fn drop(&mut self) {
        let _ = (self.host.file_close)(self.host_context, self.file);
    }
}

impl LogSink for HostSink {
    fn timestamp(&self) -> String {
        crate::format_rfc3339((self.host.timestamp_ms)(self.host_context))
    }

    fn console(&self, line: &str) -> io::Result<()> {
        console_bytes(self, line.as_bytes())?;
        console_bytes(self, b"\n")
    }

    fn flush_console(&self) -> io::Result<()> {
        let status = (self.host.console_flush)(self.host_context);
        if status == BN_OK {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    fn open_append(&self, path: &Path) -> io::Result<Box<dyn Write>> {
        let Some(bytes) = path.to_str() else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let Ok(path) = std::ffi::CString::new(bytes) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let mut file = 0;
        let status = (self.host.file_open_append)(self.host_context, path.as_ptr(), &raw mut file);
        if status != BN_OK {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(Box::new(HostFile {
            host: self.host,
            host_context: self.host_context,
            file,
        }))
    }
}

pub(super) fn imports(sink: &HostSink) -> bn_core_log::Imports {
    bn_core_log::Imports {
        console: granted(sink, catalog::text("allows.console")),
        filesystem: granted(sink, catalog::text("allows.filesystem")),
    }
}
