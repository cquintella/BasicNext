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
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use bn_abi::callback::{
    BnCallback, BnCallbackBytes, BnCallbackError, BnCallbackPayload, BnCallbackValue,
    BnCallbackValueKind,
};
use bn_abi::{BN_OK, BnLibraryDestructor, bn_ctx, bn_host_v1, bn_report};
use bn_rt::arc::{ArcCore, ObjectId, Site};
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
        let frame = frame(std::ptr::from_mut(self.frame.as_mut()).cast::<c_void>());
        frame
            .last_error
            .take()
            .unwrap_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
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
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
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

fn transfer_count(length: i64) -> Option<usize> {
    let count = usize::try_from(length).ok()?;
    (count <= HOST_TRANSFER_MAX_BYTES).then_some(count)
}

#[allow(
    unsafe_code,
    reason = "reads a C string bounded by MAX_REPORT_TEXT_BYTES"
)]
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

#[allow(
    unsafe_code,
    reason = "reads the bounded byte slice for console output"
)]
extern "C" fn console_write(host: *mut c_void, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    // SAFETY: `bytes` is non-null when `count > 0` and valid for `count` bytes.
    let slice = unsafe { bn_abi::bounded_bytes(bytes, count) };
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
    reason = "reads bounded path and writes this call's file handle into the caller's slot"
)]
extern "C" fn file_open(host: *mut c_void, path: *const c_char, file: *mut u64) -> i32 {
    if file.is_null() {
        return HOST_REFUSED;
    }
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let Some(text) = (unsafe { bn_abi::bounded_text(path) }) else {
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

#[allow(unsafe_code, reason = "reads the bounded byte slice for file output")]
extern "C" fn file_write(host: *mut c_void, file: u64, bytes: *const u8, length: i64) -> i32 {
    let Some(count) = transfer_count(length) else {
        return HOST_REFUSED;
    };
    if bytes.is_null() && count > 0 {
        return HOST_REFUSED;
    }
    // SAFETY: `bytes` is non-null when `count > 0` and valid for `count` bytes.
    let slice = unsafe { bn_abi::bounded_bytes(bytes, count) };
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
    reason = "reads class name pointer and converts payload pointer for ARC registration"
)]
extern "C" fn arc_register(
    host: *mut c_void,
    class: *const c_char,
    payload: *mut c_void,
    destructor: Option<BnLibraryDestructor>,
) -> u64 {
    if class.is_null() {
        return 0;
    }
    // SAFETY: caller passes a NUL-terminated C string for `class`.
    let class = Cow::Owned(
        unsafe { CStr::from_ptr(class) }
            .to_string_lossy()
            .into_owned(),
    );
    let address = u64::try_from(payload.expose_provenance()).expect("addresses fit 64 bits");
    let Some(arc) = frame(host).arc.as_deref_mut() else {
        return 0;
    };
    arc.register_library(class, address, destructor, Site::default())
        .bits()
}

#[allow(
    unsafe_code,
    reason = "reads class name pointer and reconstructs registered payload pointer"
)]
extern "C" fn arc_resolve(host: *mut c_void, handle: u64, class: *const c_char) -> *mut c_void {
    if handle == 0 || class.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: caller passes a NUL-terminated C string for `class`.
    let Ok(class) = (unsafe { CStr::from_ptr(class) }).to_str() else {
        return std::ptr::null_mut();
    };
    let Some(arc) = frame(host).arc.as_deref() else {
        return std::ptr::null_mut();
    };
    let Some(address) = arc.resolve_library(ObjectId::from_bits(handle), class) else {
        return std::ptr::null_mut();
    };
    std::ptr::with_exposed_provenance_mut(
        usize::try_from(address).expect("a registered address fits usize"),
    )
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
        if let Some(destructor) = destructor {
            let ptr = std::ptr::with_exposed_provenance_mut::<c_void>(
                usize::try_from(payload).expect("a registered address fits usize"),
            );
            destructor(ptr);
        }
        let Some(arc) = frame(host).arc.as_deref_mut() else {
            return -1;
        };
        if arc.finish_destroy(id).is_err() {
            return -1;
        }
    }
    0
}

struct AsyncTaskContext {
    module: bn_ir::Module,
    task: String,
    arguments: Vec<bn_value::Value>,
    host: crate::HostEnv,
    output_sink: Option<std::sync::Arc<std::sync::Mutex<Vec<u8>>>>,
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
    let mut input = std::io::Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let outcome = crate::execute_named_with_host(
        &task_ctx.module,
        &task_ctx.task,
        task_ctx.arguments.clone(),
        &mut input,
        &mut output,
        &task_ctx.host,
    );
    if !output.is_empty() {
        if let Some(sink) = &task_ctx.output_sink {
            let mut buffer = sink
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            buffer.extend_from_slice(&output);
        } else {
            use std::io::Write as _;
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(&output);
            let _ = stdout.flush();
        }
    }
    match outcome {
        Ok(bn_value::Value::Error { code, message, .. }) => {
            if !out_error.is_null() {
                let text = bn_rt::string::c_string_from_bytes(message.as_bytes());
                let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
                // SAFETY: `out_error` was checked non-null and is owned by the caller.
                unsafe {
                    *out_error = BnCallbackError {
                        code: u32::try_from(code).unwrap_or(1),
                        message: text,
                        message_length: len,
                    };
                }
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
            if !out_error.is_null() {
                let message = diag.message.to_string();
                let text = bn_rt::string::c_string_from_bytes(message.as_bytes());
                let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
                // SAFETY: `out_error` was checked non-null and is owned by the caller.
                unsafe {
                    *out_error = BnCallbackError {
                        code: 1,
                        message: text,
                        message_length: len,
                    };
                }
            }
            1
        }
    }
}

fn pack_callback_value(value: &bn_value::Value) -> BnCallbackValue {
    match value {
        bn_value::Value::Null => BnCallbackValue::null(),
        bn_value::Value::NotAvailable => BnCallbackValue {
            kind: BnCallbackValueKind::NotAvailable,
            flags: 0,
            payload: BnCallbackPayload { integer: 0 },
        },
        bn_value::Value::EndOfFile => BnCallbackValue {
            kind: BnCallbackValueKind::EndOfFile,
            flags: 0,
            payload: BnCallbackPayload { integer: 0 },
        },
        bn_value::Value::Boolean(flag) => BnCallbackValue {
            kind: BnCallbackValueKind::Boolean,
            flags: 0,
            payload: BnCallbackPayload {
                boolean: u8::from(*flag),
            },
        },
        bn_value::Value::Integer(number, _) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::try_from(*number).unwrap_or(0),
            },
        },
        bn_value::Value::Float(number, _) => BnCallbackValue {
            kind: BnCallbackValueKind::Float,
            flags: 0,
            payload: BnCallbackPayload { floating: *number },
        },
        bn_value::Value::LibraryHandle { id, .. } => BnCallbackValue {
            kind: BnCallbackValueKind::Handle,
            flags: 0,
            payload: BnCallbackPayload { handle: *id },
        },
        bn_value::Value::String(text) => {
            let ptr = bn_rt::string::c_string_from_bytes(text.as_bytes());
            BnCallbackValue {
                kind: BnCallbackValueKind::String,
                flags: 0,
                payload: BnCallbackPayload {
                    bytes: BnCallbackBytes {
                        data: ptr.cast::<u8>(),
                        length: u32::try_from(text.len()).unwrap_or(u32::MAX),
                    },
                },
            }
        }
        bn_value::Value::Date(days) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::from(*days),
            },
        },
        bn_value::Value::Time(time) => BnCallbackValue {
            kind: BnCallbackValueKind::Integer,
            flags: 0,
            payload: BnCallbackPayload {
                integer: i64::from(*time),
            },
        },
        _ => BnCallbackValue::null(),
    }
}

/// Builds a [`BnCallback`] that executes `task` in an isolated interpreter on
/// a `BNDispatch` worker thread.
#[must_use]
pub(crate) fn build_async_callback(
    module: bn_ir::Module,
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

/// Context for a `BNWeb` route/filter callback executed in an isolated interpreter.
struct WebCallbackContext {
    module: bn_ir::Module,
    task: String,
    host: crate::HostEnv,
}

#[allow(
    unsafe_code,
    reason = "drops a boxed WebCallbackContext when the server releases the callback"
)]
extern "C" fn drop_web_context(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` was created by `Box::into_raw(Box::new(WebCallbackContext { .. }))`.
    drop(unsafe { Box::from_raw(context.cast::<WebCallbackContext>()) });
}

#[allow(
    unsafe_code,
    reason = "resolves BNWeb.Request and BNWeb.Response handles registered in the thread ARC core"
)]
fn resolve_web_payload_addresses(request_id: u64, response_id: u64) -> Option<(u64, u64)> {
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
    // SAFETY: `host` is a live `bn_host_v1`.
    let arc_resolve = unsafe { (*host).arc_resolve };
    let req_ptr = arc_resolve(host_context, request_id, c"BNWeb.Request".as_ptr());
    let resp_ptr = arc_resolve(host_context, response_id, c"BNWeb.Response".as_ptr());
    if req_ptr.is_null() || resp_ptr.is_null() {
        return None;
    }
    let req_addr = u64::try_from(req_ptr.expose_provenance()).ok()?;
    let resp_addr = u64::try_from(resp_ptr.expose_provenance()).ok()?;
    Some((req_addr, resp_addr))
}

#[allow(
    unsafe_code,
    reason = "executes a Basic Next BNWeb route or filter handler in an isolated interpreter"
)]
extern "C" fn interp_web_trampoline(
    context: *mut c_void,
    arguments: *const BnCallbackValue,
    count: u32,
    _out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> u32 {
    if context.is_null() || arguments.is_null() || count < 2 {
        return 1;
    }
    // SAFETY: `context` is a live `WebCallbackContext` owned by the callback.
    let task_ctx = unsafe { &*context.cast::<WebCallbackContext>() };
    // SAFETY: `count >= 2` and `arguments` points to at least 2 `BnCallbackValue`s.
    let slice = unsafe { std::slice::from_raw_parts(arguments, 2) };
    let (request_id, response_id) = (
        // SAFETY: `BNWeb` passes `Handle` values for `Request` and `Response`.
        unsafe { slice[0].payload.handle },
        // SAFETY: as above.
        unsafe { slice[1].payload.handle },
    );
    let Some((req_addr, resp_addr)) = resolve_web_payload_addresses(request_id, response_id) else {
        return 1;
    };
    let mut input = std::io::Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let outcome = crate::validate_module(task_ctx.module.clone()).and_then(|validated| {
        let Some(function) = validated
            .as_module()
            .functions
            .iter()
            .find(|function| function.name == task_ctx.task)
        else {
            return Err(crate::runtime_error(
                bn_diag::DiagId::FUNCTION_NOT_FOUND,
                format!("function '{}' was not found", task_ctx.task),
                crate::default_span(),
            ));
        };
        crate::execute_web_handler_with_host(
            validated.as_module(),
            function,
            req_addr,
            resp_addr,
            &mut input,
            &mut output,
            &task_ctx.host,
        )
    });
    match outcome {
        Ok(bn_value::Value::Error { code, message, .. }) => {
            if !out_error.is_null() {
                let text = bn_rt::string::c_string_from_bytes(message.as_bytes());
                let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
                // SAFETY: `out_error` was checked non-null.
                unsafe {
                    *out_error = BnCallbackError {
                        code: u32::try_from(code).unwrap_or(1),
                        message: text,
                        message_length: len,
                    };
                }
            }
            1
        }
        Ok(_) => 0,
        Err(diag) => {
            if !out_error.is_null() {
                let message = diag.message.to_string();
                let text = bn_rt::string::c_string_from_bytes(message.as_bytes());
                let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
                // SAFETY: `out_error` was checked non-null.
                unsafe {
                    *out_error = BnCallbackError {
                        code: 1,
                        message: text,
                        message_length: len,
                    };
                }
            }
            1
        }
    }
}

/// Builds a [`BnCallback`] that executes a `BNWeb` `(Request, Response) -> VOID`
/// handler in an isolated interpreter.
#[must_use]
pub(crate) fn build_web_callback(
    module: bn_ir::Module,
    task: String,
    host: crate::HostEnv,
) -> BnCallback {
    let context =
        Box::into_raw(Box::new(WebCallbackContext { module, task, host })).cast::<c_void>();
    BnCallback {
        task: Some(interp_web_trampoline),
        context,
        drop_context: Some(drop_web_context),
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
    let (bits, ptr) = unsafe {
        (
            value.payload.integer.cast_unsigned(),
            value.payload.bytes.data.cast_mut().cast(),
        )
    };
    unpack_callback_result(value.kind, bits, ptr)
}

/// Converts a [`BnCallbackValueKind`] result from `bn_rt_dispatch_await` back
/// into a [`bn_value::Value`].
#[must_use]
#[allow(
    unsafe_code,
    reason = "reads a BN string returned by bn_rt_dispatch_await"
)]
pub(crate) fn unpack_callback_result(
    kind: BnCallbackValueKind,
    bits: u64,
    ptr: *mut c_void,
) -> bn_value::Value {
    match kind {
        BnCallbackValueKind::Null => bn_value::Value::Null,
        BnCallbackValueKind::NotAvailable => bn_value::Value::NotAvailable,
        BnCallbackValueKind::EndOfFile => bn_value::Value::EndOfFile,
        BnCallbackValueKind::Boolean => bn_value::Value::Boolean(bits != 0),
        BnCallbackValueKind::Integer => {
            bn_value::Value::Integer(i128::from(bits.cast_signed()), bn_types::IntegerType::Int64)
        }
        BnCallbackValueKind::Float => {
            bn_value::Value::Float(f64::from_bits(bits), bn_types::FloatType::Float64)
        }
        BnCallbackValueKind::Handle => {
            bn_value::Value::Integer(i128::from(bits.cast_signed()), bn_types::IntegerType::Int64)
        }
        BnCallbackValueKind::String => {
            let text = bn_rt::string::string_text(ptr.cast::<c_char>()).unwrap_or_default();
            let _ = bn_rt::string::bn_rt_str_release(ptr.cast::<c_char>());
            bn_value::Value::String(bn_value::shared_string(text))
        }
        BnCallbackValueKind::Bytes => bn_value::Value::Null,
    }
}

#[cfg(test)]
#[path = "library_call_tests.rs"]
mod tests;
