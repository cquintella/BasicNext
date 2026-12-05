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

use std::borrow::Cow;
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use bn_abi::callback::{BnCallback, BnCallbackError, BnCallbackValue, BnCallbackValueKind};
use bn_abi::{BN_OK, BnLibraryDestructor, bn_ctx, bn_host_v1, bn_report};
use bn_ir::Module;
use bn_rt::arc::{ArcCore, ObjectId, Site};
use bn_rt::host_abi::{
    host_string_bytes, host_string_new, host_string_release, open_mode_from_abi,
    read_host_file_into,
};
use bn_rt::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM};

mod callbacks;
pub(crate) use callbacks::unpack_callback_result;
use callbacks::{
    AsyncTaskContext, CallbackContext, callback_handle_params, pack_callback_value, run_async_task,
    run_library_callback,
};

/// A host callback refused the operation.
const HOST_REFUSED: i32 = 1;
/// Capability a descriptor names with `uses Console`.
const CAPABILITY_CONSOLE: &str = "Console";
/// Capability a descriptor names with `uses FileSystem`.
const CAPABILITY_FILESYSTEM: &str = "FileSystem";

pub type InvokeCallback<'a> = Box<dyn FnMut(u64, &[u64]) -> i32 + 'a>;

/// Copied texts from a [`bn_report`] so callers need no raw-pointer reads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReportTexts {
    pub code: i32,
    pub operation: String,
    pub message: String,
    pub cause: String,
}

struct Frame<'a> {
    output: &'a mut dyn Write,
    policy: bn_rt::Policy,
    timestamp_ms: Option<i64>,
    console_import: bool,
    filesystem_import: bool,
    files: HashMap<u64, File>,
    next: u64,
    last_error: Option<io::Error>,
    invoker: Option<InvokeCallback<'a>>,
    arc: Option<&'a mut ArcCore>,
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

impl Drop for LibraryCall<'_> {
    #[allow(
        unsafe_code,
        reason = "clears the owned bn_report so its heap strings are freed"
    )]
    fn drop(&mut self) {
        // SAFETY: `self.report` is owned by this `LibraryCall` and valid until drop.
        unsafe { bn_abi::bn_report_clear(&raw mut self.report) };
    }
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
            arc_register,
            arc_resolve,
            arc_retain,
            arc_release,
            host_string_bytes,
            host_string_new,
            host_string_release,
            file_open_mode,
            file_read,
        );
        Self {
            frame: Box::new(UnsafeCell::new(Frame {
                output,
                policy,
                timestamp_ms: Some(timestamp_ms),
                console_import,
                filesystem_import,
                files: HashMap::new(),
                next: 1,
                last_error: None,
                invoker: None,
                arc: None,
            })),
            host,
            report: bn_report::empty(),
            ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
        }
    }

    /// Creates a library call context that reads `bn_rt::timestamp_ms()` on
    /// demand only if the library invokes the host timestamp callback.
    #[must_use]
    pub fn with_lazy_clock(
        output: &'a mut dyn Write,
        policy: bn_rt::Policy,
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
            arc_register,
            arc_resolve,
            arc_retain,
            arc_release,
            host_string_bytes,
            host_string_new,
            host_string_release,
            file_open_mode,
            file_read,
        );
        Self {
            frame: Box::new(UnsafeCell::new(Frame {
                output,
                policy,
                timestamp_ms: None,
                console_import,
                filesystem_import,
                files: HashMap::new(),
                next: 1,
                last_error: None,
                invoker: None,
                arc: None,
            })),
            host,
            report: bn_report::empty(),
            ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
        }
    }

    /// Attaches the executor's ARC core for library object registration and lookup.
    #[allow(
        unsafe_code,
        reason = "exclusive access to the owned frame via &mut self"
    )]
    pub fn set_arc(&mut self, arc: &'a mut ArcCore) {
        // SAFETY: `&mut self` guarantees exclusive access to `self.frame`.
        let frame = unsafe { &mut *self.frame.get() };
        frame.arc = Some(arc);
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
            Err(self.take_io_error(io::ErrorKind::BrokenPipe))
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
            Err(self.take_io_error(io::ErrorKind::BrokenPipe))
        }
    }

    /// Opens `path` for append through the host table.
    ///
    /// # Errors
    ///
    /// The policy or the import refuses the path, or the open itself failed.
    /// The error is the one `open` returned, not a collapsed permission denial.
    pub fn open_append(&mut self, path: &Path) -> io::Result<Box<dyn Write + '_>> {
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
            _call: std::marker::PhantomData,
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

    /// Copies the report's fields into owned strings.
    #[must_use]
    #[allow(
        unsafe_code,
        reason = "reads bounded report strings owned by self.report"
    )]
    pub fn report_texts(&self) -> ReportTexts {
        ReportTexts {
            code: self.report.code,
            // SAFETY: `self.report.operation` was written by `bn_report_set` or is null.
            operation: unsafe { bn_abi::bounded_text(self.report.operation) }.unwrap_or_default(),
            // SAFETY: `self.report.message` was written by `bn_report_set` or is null.
            message: unsafe { bn_abi::bounded_text(self.report.message) }.unwrap_or_default(),
            // SAFETY: `self.report.cause` was written by `bn_report_set` or is null.
            cause: unsafe { bn_abi::bounded_text(self.report.cause) }.unwrap_or_default(),
        }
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
        self.take_io_error(io::ErrorKind::PermissionDenied)
    }

    fn take_io_error(&mut self, fallback: io::ErrorKind) -> io::Error {
        let frame = frame(std::ptr::from_mut(self.frame.as_mut()).cast::<c_void>());
        frame
            .last_error
            .take()
            .unwrap_or_else(|| io::Error::from(fallback))
    }
}

struct AppendFile<'a> {
    write: bn_abi::BnFileWrite,
    close: bn_abi::BnFileClose,
    host_context: *mut c_void,
    file: u64,
    _call: std::marker::PhantomData<&'a mut ()>,
}

impl Write for AppendFile<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Ok(length) = i64::try_from(buffer.len()) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let status = (self.write)(self.host_context, self.file, buffer.as_ptr(), length);
        if status == BN_OK {
            Ok(buffer.len())
        } else {
            Err(frame(self.host_context)
                .last_error
                .take()
                .unwrap_or_else(|| {
                    bn_abi::io_error_from_host_status(status, io::ErrorKind::BrokenPipe)
                }))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for AppendFile<'_> {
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

#[allow(unsafe_code, reason = "interp capability CStr")]
extern "C" fn allows(host: *mut c_void, capability: *const c_char) -> i32 {
    // SAFETY: `capability` is a NUL-terminated C string from the library call.
    let Some(name) = (unsafe { bn_abi::bounded_text(capability) }) else {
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

fn record_host_error(frame: &mut Frame<'_>, error: io::Error) -> i32 {
    let status = bn_abi::host_status_from_io_error(&error);
    frame.last_error = Some(error);
    status
}

#[allow(unsafe_code, reason = "interp console slice")]
extern "C" fn console_write(host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    };
    let frame = frame(host);
    match frame.output.write_all(slice) {
        Ok(()) => BN_OK,
        Err(error) => record_host_error(frame, error),
    }
}

extern "C" fn console_flush(host: *mut c_void) -> i32 {
    let frame = frame(host);
    match frame.output.flush() {
        Ok(()) => BN_OK,
        Err(error) => record_host_error(frame, error),
    }
}

#[allow(
    unsafe_code,
    reason = "reads bounded path and writes this call's file handle into the caller's slot"
)]
extern "C" fn file_open_mode(
    host: *mut c_void,
    path: *const c_char,
    mode: i32,
    file: *mut u64,
) -> i32 {
    if file.is_null() {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    }
    // SAFETY: `file` was checked non-null and is owned by the caller.
    unsafe { file.write(0) };
    let Some(open_mode) = open_mode_from_abi(mode) else {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    };
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let Some(text) = (unsafe { bn_abi::bounded_non_empty_text(path) }) else {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    };
    let handle = {
        let frame = frame(host);
        if !frame.filesystem_import || !frame.policy.allows(POLICY_FILESYSTEM) {
            return record_host_error(frame, io::Error::from(io::ErrorKind::PermissionDenied));
        }
        match frame.policy.fs().open(Path::new(&text), open_mode) {
            Ok(opened) => {
                let handle = frame.next;
                frame.next = frame.next.saturating_add(1);
                drop(frame.files.insert(handle, opened));
                handle
            }
            Err(error) => {
                return record_host_error(frame, error);
            }
        }
    };
    // SAFETY: `file` was checked non-null. The caller owns the slot.
    unsafe { file.write(handle) };
    BN_OK
}

extern "C" fn file_open(host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    file_open_mode(host, path, bn_abi::BN_FILE_OPEN_APPEND, file)
}

#[allow(unsafe_code, reason = "interp file read buffer and out_read slot")]
extern "C" fn file_read(
    host: *mut c_void,
    file: u64,
    buffer: *mut u8,
    length: i64,
    out_read: *mut i64,
) -> i32 {
    if out_read.is_null() {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    }
    // SAFETY: `out_read` was checked non-null and is owned by the caller.
    unsafe { out_read.write(0) };
    // SAFETY: `buffer` is valid for writes of `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice_mut(buffer, length) }) else {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    };
    let frame = frame(host);
    let Some(opened) = frame.files.get_mut(&file) else {
        return record_host_error(frame, io::Error::from(io::ErrorKind::BrokenPipe));
    };
    match read_host_file_into(opened, slice) {
        Ok(count) => {
            // SAFETY: `out_read` was checked non-null and is owned by the caller.
            unsafe { out_read.write(count) };
            BN_OK
        }
        Err(error) => record_host_error(frame, error),
    }
}

#[allow(unsafe_code, reason = "interp file slice")]
extern "C" fn file_write(host: *mut c_void, file: u64, bytes: *const u8, length: i64) -> i32 {
    // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
    let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
        return record_host_error(frame(host), io::Error::from(io::ErrorKind::InvalidInput));
    };
    let frame = frame(host);
    let Some(opened) = frame.files.get_mut(&file) else {
        return record_host_error(frame, io::Error::from(io::ErrorKind::BrokenPipe));
    };
    match opened.write_all(slice) {
        Ok(()) => BN_OK,
        Err(error) => record_host_error(frame, error),
    }
}

extern "C" fn file_close(host: *mut c_void, file: u64) -> i32 {
    if frame(host).files.remove(&file).is_some() {
        BN_OK
    } else {
        HOST_REFUSED
    }
}

extern "C" fn timestamp(host: *mut c_void) -> i64 {
    frame(host).timestamp_ms.unwrap_or_else(bn_rt::timestamp_ms)
}

struct RestoreInvoker<'a> {
    host: *mut c_void,
    invoker: Option<InvokeCallback<'a>>,
}

impl Drop for RestoreInvoker<'_> {
    fn drop(&mut self) {
        if let Some(invoker) = self.invoker.take() {
            let f = frame(self.host);
            if f.invoker.is_none() {
                f.invoker = Some(invoker);
            }
        }
    }
}

#[allow(
    unsafe_code,
    reason = "reads argument slice from caller pointer and length"
)]
extern "C" fn invoke(host: *mut c_void, callback: u64, arguments: *const u64, count: i64) -> i32 {
    // Move `invoker` out before calling it so `&mut Frame` is not held across
    // any reentrant host callback (e.g. `console_write`, `allows`).
    let invoker = frame(host).invoker.take();
    let Some(invoker) = invoker else {
        return HOST_REFUSED;
    };
    let args = if arguments.is_null() || count <= 0 {
        &[][..]
    } else {
        let Ok(len) = usize::try_from(count) else {
            frame(host).invoker = Some(invoker);
            return HOST_REFUSED;
        };
        if len > 256 {
            frame(host).invoker = Some(invoker);
            return HOST_REFUSED;
        }
        // SAFETY: caller guarantees valid arguments buffer for count elements
        unsafe { std::slice::from_raw_parts(arguments, len) }
    };
    let mut guard = RestoreInvoker {
        host,
        invoker: Some(invoker),
    };
    let Some(func) = guard.invoker.as_mut() else {
        return HOST_REFUSED;
    };
    func(callback, args)
}

#[allow(
    unsafe_code,
    reason = "reads bounded class name pointer and converts payload pointer for ARC registration"
)]
extern "C" fn arc_register(
    host: *mut c_void,
    class: *const c_char,
    payload: *mut c_void,
    destructor: Option<BnLibraryDestructor>,
) -> u64 {
    // SAFETY: caller passes a NUL-terminated C string for `class`.
    let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
        return 0;
    };
    let address = u64::try_from(payload.expose_provenance()).expect("addresses fit 64 bits");
    let Some(arc) = frame(host).arc.as_deref_mut() else {
        return 0;
    };
    arc.register_library(Cow::Owned(class), address, destructor, Site::default())
        .bits()
}

#[allow(
    unsafe_code,
    reason = "reads bounded class name pointer and reconstructs registered payload pointer"
)]
extern "C" fn arc_resolve(host: *mut c_void, handle: u64, class: *const c_char) -> *mut c_void {
    if handle == 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: caller passes a NUL-terminated C string for `class`.
    let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
        return std::ptr::null_mut();
    };
    let Some(arc) = frame(host).arc.as_deref() else {
        return std::ptr::null_mut();
    };
    let Some(address) = arc.resolve_library(ObjectId::from_bits(handle), &class) else {
        return std::ptr::null_mut();
    };
    bn_abi::payload_ptr(address)
}

extern "C" fn arc_retain(host: *mut c_void, handle: u64) -> i32 {
    let Some(arc) = frame(host).arc.as_deref_mut() else {
        return -1;
    };
    match arc.retain(ObjectId::from_bits(handle), Site::default()) {
        Ok(_) => 0,
        Err(_) => -1,
    }
}

extern "C" fn arc_release(host: *mut c_void, handle: u64) -> i32 {
    let id = ObjectId::from_bits(handle);
    let library = {
        let Some(arc) = frame(host).arc.as_deref_mut() else {
            return -1;
        };
        let Ok(last) = arc.release(id, Site::default()) else {
            return -1;
        };
        if last {
            arc.library_destructor(id)
        } else {
            None
        }
    };
    if let Some((destructor, payload)) = library {
        bn_abi::run_library_destructor(destructor, payload);
        let Some(arc) = frame(host).arc.as_deref_mut() else {
            return -1;
        };
        if arc.finish_destroy(id).is_err() {
            return -1;
        }
    }
    0
}

#[allow(
    unsafe_code,
    reason = "drops heap-allocated AsyncTaskContext passed through C ABI"
)]
extern "C" fn drop_async_context(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` was created by `Box::into_raw(Box::new(AsyncTaskContext { .. }))`
    // and is dropped at most once when the task completes or is cancelled.
    drop(unsafe { Box::from_raw(context.cast::<AsyncTaskContext>()) });
}

#[allow(
    unsafe_code,
    reason = "drops a boxed CallbackContext when the library releases the callback"
)]
extern "C" fn drop_callback_context(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` was created by `Box::into_raw(Box::new(CallbackContext { .. }))`.
    drop(unsafe { Box::from_raw(context.cast::<CallbackContext>()) });
}

#[allow(
    unsafe_code,
    reason = "writes error payload to caller-owned BnCallbackError pointer"
)]
unsafe fn write_callback_error(out_error: *mut BnCallbackError, code: u32, message: &str) {
    if out_error.is_null() {
        return;
    }
    let text = bn_rt::string::c_string_from_bytes(message.as_bytes());
    let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
    // SAFETY: caller guarantees `out_error` is valid for writes when non-null.
    unsafe {
        *out_error = BnCallbackError {
            code,
            message: text,
            message_length: len,
        };
    }
}

#[allow(
    unsafe_code,
    reason = "writes the outcome of an interpreter callback to caller-owned C ABI pointers"
)]
fn write_callback_outcome(
    outcome: Result<bn_value::Value, bn_diag::Diagnostic>,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> u32 {
    match outcome {
        Ok(bn_value::Value::Error { code, message, .. }) => {
            // SAFETY: `out_error` is checked non-null inside `write_callback_error`.
            unsafe {
                write_callback_error(out_error, u32::try_from(code).unwrap_or(1), &message);
            }
            1
        }
        Ok(value) => {
            if !out_result.is_null() {
                let packed = pack_callback_value(&value);
                // SAFETY: `out_result` was checked non-null and is owned by the caller.
                unsafe { *out_result = packed };
            }
            0
        }
        Err(diag) => {
            // SAFETY: `out_error` is checked non-null inside `write_callback_error`.
            unsafe {
                write_callback_error(out_error, 1, diag.message.as_ref());
            }
            1
        }
    }
}

#[allow(
    unsafe_code,
    reason = "executes a Basic Next async task on a dispatch worker thread"
)]
extern "C" fn interp_async_trampoline(
    context: *mut c_void,
    _arguments: *const BnCallbackValue,
    _count: u32,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> u32 {
    if context.is_null() {
        return 1;
    }
    // SAFETY: `context` is a live `AsyncTaskContext` owned by the worker closure
    // until `drop_async_context` runs after this call returns.
    let task_ctx = unsafe { &*context.cast::<AsyncTaskContext>() };
    write_callback_outcome(run_async_task(task_ctx), out_result, out_error)
}

#[allow(
    unsafe_code,
    reason = "resolves library handles registered in the thread ARC core"
)]
fn resolve_callback_handle(handle_id: u64, qualified_class: &str) -> Option<u64> {
    let ctx = bn_rt::bn_abi_program_context();
    if ctx.is_null() {
        return None;
    }
    // SAFETY: `ctx` is the live program context for this thread.
    let host = unsafe { (*ctx).host };
    // SAFETY: `ctx` is valid.
    let host_context = unsafe { (*ctx).host_context };
    if host.is_null() {
        return None;
    }
    let class_cstr = CString::new(qualified_class).ok()?;
    // SAFETY: `host` is a live `bn_host_v1`.
    let arc_resolve = unsafe { (*host).arc_resolve };
    let ptr = arc_resolve(host_context, handle_id, class_cstr.as_ptr());
    if ptr.is_null() {
        return None;
    }
    u64::try_from(ptr.expose_provenance()).ok()
}

#[allow(
    unsafe_code,
    reason = "executes a Basic Next library callback in an isolated interpreter"
)]
extern "C" fn interp_callback_trampoline(
    context: *mut c_void,
    arguments: *const BnCallbackValue,
    count: u32,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> u32 {
    if context.is_null() {
        return 1;
    }
    // SAFETY: `context` is a live `CallbackContext` owned by the callback.
    let task_ctx = unsafe { &*context.cast::<CallbackContext>() };
    let slice = if arguments.is_null() || count == 0 {
        &[]
    } else {
        // SAFETY: caller guarantees `arguments` points to `count` valid `BnCallbackValue`s.
        unsafe { std::slice::from_raw_parts(arguments, count as usize) }
    };
    let mut resolved_args = Vec::with_capacity(slice.len());
    for (index, item) in slice.iter().enumerate() {
        if item.kind == BnCallbackValueKind::Handle {
            let Some((provider, kind)) = task_ctx.handle_params.get(index).and_then(Option::as_ref)
            else {
                return 1;
            };
            // SAFETY: caller passes a handle payload when kind == Handle.
            let handle_id = unsafe { item.payload.handle };
            let qualified = format!("{provider}.{kind}");
            let Some(address) = resolve_callback_handle(handle_id, &qualified) else {
                return 1;
            };
            resolved_args.push(crate::CallbackArgument::LibraryHandle {
                provider: provider.clone(),
                kind: kind.clone(),
                address,
            });
        } else {
            resolved_args.push(crate::CallbackArgument::Value(unpack_callback_value(item)));
        }
    }
    write_callback_outcome(
        run_library_callback(task_ctx, resolved_args),
        out_result,
        out_error,
    )
}

/// Builds a [`BnCallback`] that executes `task` in an isolated interpreter on
/// a worker thread.
#[must_use]
pub(crate) fn build_async_callback(
    module: Module,
    task: String,
    arguments: Vec<bn_value::Value>,
    host: crate::HostEnv,
    output_sink: Option<std::sync::Arc<std::sync::Mutex<Vec<u8>>>>,
) -> BnCallback {
    let context = Box::into_raw(Box::new(AsyncTaskContext {
        module,
        task,
        arguments,
        host,
        output_sink,
    }))
    .cast::<c_void>();
    BnCallback {
        task: Some(interp_async_trampoline),
        context,
        drop_context: Some(drop_async_context),
        arguments: std::ptr::null(),
        argument_count: 0,
    }
}

/// Builds a [`BnCallback`] that executes a library callback in an isolated
/// interpreter.
#[must_use]
pub(crate) fn build_callback(
    module: Module,
    task: String,
    host: crate::HostEnv,
    output_sink: Option<std::sync::Arc<std::sync::Mutex<Vec<u8>>>>,
) -> BnCallback {
    let handle_params = callback_handle_params(&module, &task);
    let context = Box::into_raw(Box::new(CallbackContext {
        module,
        task,
        handle_params,
        host,
        output_sink,
    }))
    .cast::<c_void>();
    BnCallback {
        task: Some(interp_callback_trampoline),
        context,
        drop_context: Some(drop_callback_context),
        arguments: std::ptr::null(),
        argument_count: 0,
    }
}

#[allow(
    unsafe_code,
    reason = "reads a scalar or string payload from a BnCallbackValue union"
)]
pub(crate) fn unpack_callback_value(value: &BnCallbackValue) -> bn_value::Value {
    // SAFETY: `value` was populated by a task trampoline with matching `kind` and `payload`.
    let bits = unsafe { value.payload.integer }.cast_unsigned();
    // SAFETY: union bytes pointer is read only when `value.kind` is `String`.
    let ptr = unsafe { value.payload.bytes }.data.cast_mut().cast();
    unpack_callback_result(value.kind, bits, ptr)
}

#[allow(
    unsafe_code,
    reason = "invokes a dynamically loaded symbol whose signature was verified via bn-interface-1 hash"
)]
pub(crate) fn invoke_dynamic_symbol(
    ptr: bn_native_loader::SymbolPtr,
    ctx: &bn_ctx,
    args: &[bn_abi::thunk::Argument],
    result: bn_abi::thunk::ResultShape,
) -> Result<bn_abi::thunk::Value, bn_abi::thunk::Failure> {
    // SAFETY: `NativeProvider::load_dynamic` verified the provider's 32-byte
    // `bn-interface-1` hash against the descriptor, and arguments were marshalled
    // against that descriptor's exact parameter and result shapes.
    unsafe { bn_native_loader::call_symbol(ptr, ctx, args, result) }
}

#[cfg(test)]
#[path = "library_call_tests.rs"]
mod tests;
