// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The host a log export calls through its context, and the context a
//! compiled program passes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use bn_abi::{BN_OK, MAX_REPORT_TEXT_BYTES, bn_ctx, bn_host_v1, bn_report};
use bn_core_log::LogSink;
use bn_core_log::catalog;

use crate::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM, allows};

/// The longest capability name or path a host callback will read.
const HOST_TEXT_MAX_BYTES: usize = MAX_REPORT_TEXT_BYTES;
/// The most bytes one console or file write accepts.
const HOST_TRANSFER_MAX_BYTES: usize = 1024 * 1024;
/// A host callback refused the operation.
const HOST_REFUSED: i32 = 1;

struct OpenFiles {
    next: u64,
    files: HashMap<u64, File>,
}

fn open_files() -> std::sync::MutexGuard<'static, OpenFiles> {
    static OPEN: LazyLock<Mutex<OpenFiles>> = LazyLock::new(|| {
        Mutex::new(OpenFiles {
            next: 1,
            files: HashMap::new(),
        })
    });
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A NUL-terminated host string, or `None` when it has no terminator in
/// [`HOST_TEXT_MAX_BYTES`] or is not UTF-8. A null pointer is empty.
#[allow(unsafe_code, reason = "a C string has no safe bounded read")]
fn host_text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return Some(String::new());
    }
    let bytes = text.cast::<u8>();
    let mut owned = Vec::new();
    for index in 0..=HOST_TEXT_MAX_BYTES {
        // SAFETY: `index` stays inside the bound this function documents.
        let at = unsafe { bytes.add(index) };
        // SAFETY: one byte at that index.
        let byte = unsafe { at.read() };
        if byte == 0 {
            return String::from_utf8(owned).ok();
        }
        if index == HOST_TEXT_MAX_BYTES {
            return None;
        }
        owned.push(byte);
    }
    None
}

fn transfer_count(length: i64) -> Option<usize> {
    let count = usize::try_from(length).ok()?;
    (count <= HOST_TRANSFER_MAX_BYTES).then_some(count)
}

extern "C" fn program_allows(_host: *mut c_void, capability: *const c_char) -> i32 {
    let Some(name) = host_text(capability) else {
        return HOST_REFUSED;
    };
    let granted = if name == catalog::text("allows.console") {
        allows(POLICY_CONSOLE)
    } else if name == catalog::text("allows.filesystem") {
        allows(POLICY_FILESYSTEM)
    } else {
        false
    };
    if granted { BN_OK } else { HOST_REFUSED }
}

#[allow(unsafe_code, reason = "reads the byte span the host callback received")]
extern "C" fn program_console_write(_host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    // SAFETY: `bytes` addresses `count` bytes, or the count is zero.
    let slice = unsafe { std::slice::from_raw_parts(bytes, count) };
    crate::libc_write_stdout(slice).map_or(HOST_REFUSED, |()| BN_OK)
}

extern "C" fn program_console_flush(_host: *mut c_void) -> i32 {
    crate::libc_fflush().map_or(HOST_REFUSED, |()| BN_OK)
}

#[allow(unsafe_code, reason = "writes the file handle into the caller's slot")]
extern "C" fn program_file_open(_host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        return HOST_REFUSED;
    }
    let Some(text) = host_text(path) else {
        return HOST_REFUSED;
    };
    let opened = crate::policy::open_path(Path::new(&text), crate::secure_fs::OpenMode::Append);
    let Ok(opened) = opened else {
        return HOST_REFUSED;
    };
    let mut files = open_files();
    let handle = files.next;
    files.next = files.next.saturating_add(1);
    drop(files.files.insert(handle, opened));
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
}

#[allow(unsafe_code, reason = "reads the byte span the host callback received")]
extern "C" fn program_file_write(
    _host: *mut c_void,
    file: u64,
    bytes: *const u8,
    length: i64,
) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    let mut files = open_files();
    let Some(opened) = files.files.get_mut(&file) else {
        return HOST_REFUSED;
    };
    // SAFETY: `bytes` addresses `count` bytes, or the count is zero.
    let slice = unsafe { std::slice::from_raw_parts(bytes, count) };
    opened.write_all(slice).map_or(HOST_REFUSED, |()| BN_OK)
}

extern "C" fn program_file_close(_host: *mut c_void, file: u64) -> i32 {
    let mut files = open_files();
    if files.files.remove(&file).is_some() {
        BN_OK
    } else {
        HOST_REFUSED
    }
}

extern "C" fn program_timestamp(_host: *mut c_void) -> i64 {
    crate::timestamp_ms()
}

extern "C" fn program_invoke(
    _host: *mut c_void,
    _callback: u64,
    _arguments: *const u64,
    _count: i64,
) -> i32 {
    HOST_REFUSED
}

struct ProgramSlot {
    host: bn_host_v1,
    report: bn_report,
    ctx: bn_ctx,
}

fn program_slot() -> ProgramSlot {
    let host = bn_host_v1::new(
        program_allows,
        program_console_write,
        program_console_flush,
        program_file_open,
        program_file_write,
        program_file_close,
        program_timestamp,
        program_invoke,
    );
    ProgramSlot {
        host,
        report: bn_report::empty(),
        ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
    }
}

thread_local! {
    static PROGRAM: RefCell<ProgramSlot> = RefCell::new(program_slot());
}

/// The context a compiled program passes into a log export. Its host is
/// process stdout, the runtime filesystem policy and the runtime clock.
#[allow(
    unsafe_code,
    reason = "the returned pointer addresses this thread's slot"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_program_context() -> *const bn_ctx {
    PROGRAM.with(|slot| {
        let slot = &mut *slot.borrow_mut();
        slot.ctx.host = &raw const slot.host;
        slot.ctx.report = &raw mut slot.report;
        &raw const slot.ctx
    })
}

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
