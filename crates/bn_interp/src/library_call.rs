// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One library call's context on the interpreter.
//!
//! The host writes to the executor's output and opens files under the
//! `HostEnv` policy this call cloned. The clone is the ceiling: nothing here
//! grants a capability the policy does not already allow. Callbacks are the
//! only way a library reaches the host.

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use bn_abi::{BN_OK, bn_ctx, bn_host_v1, bn_report};
use bn_rt::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM};

/// The most bytes one console or file write accepts.
const HOST_TRANSFER_MAX_BYTES: usize = 1024 * 1024;
/// A host callback refused the operation.
const HOST_REFUSED: i32 = 1;
/// Capability a descriptor names with `uses Console`.
const CAPABILITY_CONSOLE: &str = "Console";
/// Capability a descriptor names with `uses FileSystem`.
const CAPABILITY_FILESYSTEM: &str = "FileSystem";

pub type InvokeCallback<'a> = Box<dyn FnMut(u64, &[u64]) -> i32 + 'a>;

struct Frame<'a> {
    output: &'a mut dyn Write,
    policy: bn_rt::Policy,
    timestamp_ms: i64,
    console_import: bool,
    filesystem_import: bool,
    files: HashMap<u64, File>,
    next: u64,
    last_error: Option<io::Error>,
    invoker: Option<InvokeCallback<'a>>,
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        self.files.clear();
    }
}

/// The context of one interpreter library call. Pointers into it are refreshed
/// at each method; `new` does not store them, so a move cannot dangle.
pub struct LibraryCall<'a> {
    frame: Box<UnsafeCell<Frame<'a>>>,
    host: bn_host_v1,
    report: bn_report,
    ctx: bn_ctx,
}

impl std::fmt::Debug for LibraryCall<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LibraryCall")
    }
}

impl<'a> LibraryCall<'a> {
    #[must_use]
    pub fn new(
        output: &'a mut dyn Write,
        policy: bn_rt::Policy,
        timestamp_ms: i64,
        console_import: bool,
        filesystem_import: bool,
    ) -> Self {
        let host = bn_host_v1::new(
            allows,
            console_write,
            console_flush,
            file_open,
            file_write,
            file_close,
            timestamp,
            invoke,
        );
        Self {
            frame: Box::new(UnsafeCell::new(Frame {
                output,
                policy,
                timestamp_ms,
                console_import,
                filesystem_import,
                files: HashMap::new(),
                next: 1,
                last_error: None,
                invoker: None,
            })),
            host,
            report: bn_report::empty(),
            ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
        }
    }

    /// Writes exactly `bytes`. The caller adds a newline when it wants one.
    ///
    /// # Errors
    ///
    /// The writer failed, or `bytes` is longer than the transfer bound.
    pub fn console(&mut self, bytes: &[u8]) -> io::Result<()> {
        let (host_context, host) = self.prepare();
        let Ok(length) = i64::try_from(bytes.len()) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let status = (host.console_write)(host_context, bytes.as_ptr(), length);
        if status == BN_OK {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    /// # Errors
    ///
    /// The writer failed to flush.
    pub fn flush(&mut self) -> io::Result<()> {
        let (host_context, host) = self.prepare();
        let status = (host.console_flush)(host_context);
        if status == BN_OK {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    /// Opens `path` for append through the host table.
    ///
    /// # Errors
    ///
    /// The policy or the import refuses the path, or the open itself failed.
    /// The error is the one `open` returned, not a collapsed permission denial.
    pub fn open_append(&mut self, path: &Path) -> io::Result<Box<dyn Write>> {
        let Some(text) = path.to_str() else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let Ok(path) = CString::new(text) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let (host_context, host) = self.prepare();
        let mut file = 0;
        let status = (host.file_open_append)(host_context, path.as_ptr(), &raw mut file);
        if status != BN_OK {
            return Err(self.take_error());
        }
        Ok(Box::new(AppendFile {
            write: host.file_write,
            close: host.file_close,
            host_context,
            file,
        }))
    }

    /// The clock stored for this call, read through the host table.
    #[must_use]
    pub fn timestamp_ms(&mut self) -> i64 {
        let (host_context, host) = self.prepare();
        (host.timestamp_ms)(host_context)
    }

    /// The context of this call, with its host and report pointers current.
    pub fn with_context<T>(&mut self, body: impl FnOnce(&bn_ctx) -> T) -> T {
        self.prepare();
        body(&self.ctx)
    }

    /// The report the last call wrote, or an empty report.
    #[must_use]
    pub fn report(&self) -> bn_report {
        self.report
    }

    /// Installs a reentrant callback invoker for this call.
    pub fn set_invoker<F>(&mut self, f: F)
    where
        F: FnMut(u64, &[u64]) -> i32 + 'a,
    {
        let frame = frame(std::ptr::from_mut(self.frame.as_mut()).cast::<c_void>());
        frame.invoker = Some(Box::new(f));
    }

    /// Whether this call grants `name`. An unknown name is refused.
    #[must_use]
    pub fn allows(&mut self, name: &str) -> bool {
        let Ok(capability) = CString::new(name) else {
            return false;
        };
        let (host_context, host) = self.prepare();
        (host.allows)(host_context, capability.as_ptr()) == BN_OK
    }

    fn prepare(&mut self) -> (*mut c_void, bn_host_v1) {
        let host_context = std::ptr::from_mut(self.frame.as_mut()).cast::<c_void>();
        self.ctx.host = &raw const self.host;
        self.ctx.host_context = host_context;
        self.ctx.report = &raw mut self.report;
        (host_context, self.host)
    }

    fn take_error(&mut self) -> io::Error {
        let frame = frame(std::ptr::from_mut(self.frame.as_mut()).cast::<c_void>());
        frame
            .last_error
            .take()
            .unwrap_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
    }
}

struct AppendFile {
    write: bn_abi::BnFileWrite,
    close: bn_abi::BnFileClose,
    host_context: *mut c_void,
    file: u64,
}

impl Write for AppendFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Ok(length) = i64::try_from(buffer.len()) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let status = (self.write)(self.host_context, self.file, buffer.as_ptr(), length);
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

impl Drop for AppendFile {
    fn drop(&mut self) {
        let _ = (self.close)(self.host_context, self.file);
    }
}

#[allow(unsafe_code, reason = "the host context is this call's frame")]
fn frame<'a>(host: *mut c_void) -> &'a mut Frame<'a> {
    let cell = host.cast::<UnsafeCell<Frame<'a>>>();
    let value = UnsafeCell::raw_get(cell);
    // SAFETY: `prepare` published this box, and the callback is the only
    // reader of the frame until it returns. The `LibraryCall` stays alive.
    unsafe { &mut *value }
}

fn transfer_count(length: i64) -> Option<usize> {
    let count = usize::try_from(length).ok()?;
    (count <= HOST_TRANSFER_MAX_BYTES).then_some(count)
}

extern "C" fn allows(host: *mut c_void, capability: *const c_char) -> i32 {
    let Some(name) = bn_abi::bounded_text(capability) else {
        return HOST_REFUSED;
    };
    let frame = frame(host);
    let granted = match name.as_str() {
        CAPABILITY_CONSOLE => frame.console_import && frame.policy.allows(POLICY_CONSOLE),
        CAPABILITY_FILESYSTEM => frame.filesystem_import && frame.policy.allows(POLICY_FILESYSTEM),
        _ => false,
    };
    if granted { BN_OK } else { HOST_REFUSED }
}

extern "C" fn console_write(host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    let slice = bn_abi::bounded_bytes(bytes, count);
    frame(host)
        .output
        .write_all(slice)
        .map_or(HOST_REFUSED, |()| BN_OK)
}

extern "C" fn console_flush(host: *mut c_void) -> i32 {
    frame(host).output.flush().map_or(HOST_REFUSED, |()| BN_OK)
}

#[allow(
    unsafe_code,
    reason = "writes this call's file handle into the caller's slot"
)]
extern "C" fn file_open(host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        return HOST_REFUSED;
    }
    let Some(text) = bn_abi::bounded_text(path) else {
        frame(host).last_error = Some(io::Error::from(io::ErrorKind::InvalidInput));
        return HOST_REFUSED;
    };
    let handle = {
        let frame = frame(host);
        if !frame.filesystem_import || !frame.policy.allows(POLICY_FILESYSTEM) {
            frame.last_error = Some(io::Error::from(io::ErrorKind::PermissionDenied));
            return HOST_REFUSED;
        }
        match frame
            .policy
            .fs()
            .open(Path::new(&text), bn_rt::secure_fs::OpenMode::Append)
        {
            Ok(opened) => {
                let handle = frame.next;
                frame.next = frame.next.saturating_add(1);
                drop(frame.files.insert(handle, opened));
                handle
            }
            Err(error) => {
                frame.last_error = Some(error);
                return HOST_REFUSED;
            }
        }
    };
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
}

extern "C" fn file_write(host: *mut c_void, file: u64, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    let slice = bn_abi::bounded_bytes(bytes, count);
    let frame = frame(host);
    let Some(opened) = frame.files.get_mut(&file) else {
        return HOST_REFUSED;
    };
    opened.write_all(slice).map_or(HOST_REFUSED, |()| BN_OK)
}

extern "C" fn file_close(host: *mut c_void, file: u64) -> i32 {
    if frame(host).files.remove(&file).is_some() {
        BN_OK
    } else {
        HOST_REFUSED
    }
}

extern "C" fn timestamp(host: *mut c_void) -> i64 {
    frame(host).timestamp_ms
}

#[allow(
    unsafe_code,
    reason = "reads argument slice from caller pointer and length"
)]
extern "C" fn invoke(host: *mut c_void, callback: u64, arguments: *const u64, count: i64) -> i32 {
    let f = frame(host);
    if let Some(invoker) = f.invoker.as_mut() {
        let args = if arguments.is_null() || count <= 0 {
            &[][..]
        } else {
            let Ok(len) = usize::try_from(count) else {
                return HOST_REFUSED;
            };
            if len > 256 {
                return HOST_REFUSED;
            }
            // SAFETY: caller guarantees valid arguments buffer for count elements
            unsafe { std::slice::from_raw_parts(arguments, len) }
        };
        invoker(callback, args)
    } else {
        HOST_REFUSED
    }
}

#[cfg(test)]
mod tests {
    use super::LibraryCall;
    use crate::HostEnv;
    use bn_rt::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM};

    #[test]
    fn a_narrowed_policy_keeps_console_bytes_and_refuses_files() {
        let host = HostEnv::system(Vec::new()).without_filesystem();
        let policy = host.policy().clone();
        assert!(policy.allows(POLICY_CONSOLE));
        assert!(!policy.allows(POLICY_FILESYSTEM));
        let mut output = Vec::new();
        {
            let mut call = LibraryCall::new(&mut output, policy, 1_700_000_000_000, true, true);
            call.console(b"hi").expect("console write");
            assert!(call.allows("Console"));
            assert!(!call.allows("FileSystem"));
            assert!(!call.allows("Other"));
            assert!(
                call.open_append(std::path::Path::new("denied.log"))
                    .is_err()
            );
            assert_eq!(call.timestamp_ms(), 1_700_000_000_000);

            let mut outcome = 0;
            let args = [42u64];
            call.with_context(|ctx| {
                outcome = call_invoke(ctx, 101, &args);
            });
            assert_eq!(outcome, super::HOST_REFUSED);

            let received = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let rec = received.clone();
            call.set_invoker(move |callback, arguments| {
                rec.store(callback + arguments[0], std::sync::atomic::Ordering::SeqCst);
                bn_abi::BN_OK
            });
            call.with_context(|ctx| {
                outcome = call_invoke(ctx, 101, &args);
            });
            assert_eq!(outcome, bn_abi::BN_OK);
            assert_eq!(received.load(std::sync::atomic::Ordering::SeqCst), 143);
        }
        assert_eq!(output, b"hi");
    }

    #[allow(unsafe_code, reason = "test helper invokes through C ABI table")]
    fn call_invoke(ctx: &bn_abi::bn_ctx, callback: u64, args: &[u64]) -> i32 {
        unsafe {
            let func = (*(*ctx).host).invoke;
            func(
                (*ctx).host_context,
                callback,
                args.as_ptr(),
                args.len() as i64,
            )
        }
    }
}
