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
use std::ffi::{CString, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use bn_abi::callback::{BnCallback, BnCallbackError, BnCallbackValue, BnCallbackValueKind};
use bn_abi::{BN_OK, BnLibraryDestructor, bn_ctx, bn_host_v1, bn_report};
use bn_rt::arc::{ArcCore, ObjectId, Site};
use bn_rt::host_table_abi::{
    ARC_FAILED, ARC_OK, ArcRelease, HostFiles, HostServices, NO_HANDLE as NO_OBJECT,
};
use bn_rt::secure_fs::OpenMode;

mod callbacks;
pub(crate) use callbacks::unpack_callback_result;
use callbacks::{
    AsyncTaskContext, CallbackContext, callback_handle_params, pack_callback_value, run_async_task,
    run_library_callback,
};

pub type InvokeCallback<'a> = Box<dyn FnMut(u64, &[u64]) -> i32 + 'a>;

/// The program-wide table of files native libraries hold open until
/// `file_close`; it closes what is left when the program ends.
pub type LibraryFiles = std::sync::Arc<std::sync::Mutex<HostFiles>>;

/// The archive of a native library, the owner of the host files it opens.
pub type LibraryOwner = std::sync::Arc<[u8]>;

/// Copied texts from a [`bn_report`] so callers need no raw-pointer reads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReportTexts {
    /// The domain of a forwarded `Error`, else empty.
    pub domain: String,
    pub code: i32,
    pub operation: String,
    pub message: String,
    pub cause: String,
}

/// The `Error` of a failed core `ASYNC` submit or `AWAIT`: the runtime's
/// recorded code, else the status it returned (`TIMEOUT`, `TASK_FAILED`,
/// `STOPPED`; 0.7.md, "AWAIT"), as `bn_rt::task_abi` gives compiled code.
pub(crate) fn core_task_error_value(report: &ReportTexts, status: i32) -> bn_value::Value {
    let code = if report.code == 0 {
        status
    } else {
        report.code
    };
    bn_value::Value::domain_error(
        bn_types::error_codes::TASK_DOMAIN,
        code,
        report.operation.as_str(),
        report.message.as_str(),
        report.cause.as_str(),
    )
}

struct Frame<'a> {
    output: &'a mut dyn Write,
    policy: bn_rt::Policy,
    timestamp_ms: Option<i64>,
    files: crate::LibraryFiles,
    /// The archive of the called library: the owner of the files it opens.
    owner: LibraryOwner,
    last_error: Option<io::Error>,
    invoker: Option<InvokeCallback<'a>>,
    arc: Option<&'a mut ArcCore>,
    borrowed_regions: Vec<(usize, ObjectId)>,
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
        unsafe { bn_rt::bn_report_clear(&raw mut self.report) };
    }
}

impl std::fmt::Debug for LibraryCall<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LibraryCall")
    }
}

impl<'a> LibraryCall<'a> {
    /// Creates a library call context whose host clock is `timestamp_ms`.
    #[must_use]
    pub fn new(output: &'a mut dyn Write, policy: bn_rt::Policy, timestamp_ms: i64) -> Self {
        Self::with_clock(
            output,
            policy,
            crate::LibraryFiles::default(),
            Some(timestamp_ms),
        )
    }

    /// Creates a library call context that reads `bn_rt::timestamp_ms()` on
    /// demand only if the library invokes the host timestamp callback. `files`
    /// is the program's table: a file the library opens stays open there
    /// until `file_close`.
    #[must_use]
    pub fn with_lazy_clock(
        output: &'a mut dyn Write,
        policy: bn_rt::Policy,
        files: crate::LibraryFiles,
    ) -> Self {
        Self::with_clock(output, policy, files, None)
    }

    fn with_clock(
        output: &'a mut dyn Write,
        policy: bn_rt::Policy,
        files: crate::LibraryFiles,
        timestamp_ms: Option<i64>,
    ) -> Self {
        Self {
            frame: Box::new(UnsafeCell::new(Frame {
                output,
                policy,
                timestamp_ms,
                files,
                owner: LibraryOwner::default(),
                last_error: None,
                invoker: None,
                arc: None,
                borrowed_regions: Vec::new(),
            })),
            host: bn_rt::host_table_abi::table::<Frame<'a>>(),
            report: bn_report::empty(),
            ctx: bn_ctx::new(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()),
        }
    }

    /// Names the called library: the files it opens are its own.
    pub fn set_owner(&mut self, owner: LibraryOwner) {
        self.frame.get_mut().owner = owner;
    }

    /// Attaches the executor's ARC core for library object registration and lookup.
    pub fn set_arc(&mut self, arc: &'a mut ArcCore) {
        self.frame.get_mut().arc = Some(arc);
    }

    /// Records which binding parameters received a pinned buffer.
    pub(crate) fn record_borrowed_regions(
        &mut self,
        indices: impl IntoIterator<Item = usize>,
        arguments: &[bn_value::Value],
    ) {
        self.frame.get_mut().borrowed_regions = indices
            .into_iter()
            .filter_map(|index| match arguments.get(index) {
                Some(bn_value::Value::Pointer { handle, .. }) => {
                    Some((index, ObjectId::from_parts(handle.slot, handle.generation)))
                }
                _ => None,
            })
            .collect();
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
            // SAFETY: `self.report.domain` was written by the library or is null.
            domain: unsafe { bn_abi::bounded_text(self.report.domain) }.unwrap_or_default(),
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
        self.frame.get_mut().invoker = Some(Box::new(f));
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
        self.ctx = self.ctx.of_copy(bn_copy_abi::bn_copy_abi_id());
        (host_context, self.host)
    }

    fn take_error(&mut self) -> io::Error {
        self.take_io_error(io::ErrorKind::PermissionDenied)
    }

    fn take_io_error(&mut self, fallback: io::ErrorKind) -> io::Error {
        self.frame
            .get_mut()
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

impl AppendFile<'_> {
    /// The detail the host kept of this file's last failure.
    #[allow(
        unsafe_code,
        reason = "the host context is the frame of the call this file borrows"
    )]
    fn last_error(&self) -> Option<io::Error> {
        // SAFETY: `host_context` is the frame of the `LibraryCall` this file
        // borrows (`_call`), alive while the file is; no host entry runs now.
        unsafe { Frame::with_context(self.host_context, |frame| frame.last_error.take()) }
    }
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
            Err(self.last_error().unwrap_or_else(|| {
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

impl<'a> HostServices for Frame<'a> {
    type Invoker = InvokeCallback<'a>;

    #[allow(
        unsafe_code,
        reason = "the host context is the frame `LibraryCall::prepare` published"
    )]
    unsafe fn with_context<T>(host: *mut c_void, body: impl FnOnce(&mut Self) -> T) -> T {
        let cell = host.cast::<UnsafeCell<Self>>();
        // SAFETY: `prepare` published this boxed frame as the host context and
        // the `LibraryCall` keeps it alive for the call; the caller holds no
        // other borrow of it while `body` runs (`HostServices` contract).
        body(unsafe { &mut *UnsafeCell::raw_get(cell) })
    }

    fn allows(&self, capability: u64) -> bool {
        self.policy.allows(capability)
    }

    fn allows_filesystem(&self) -> bool {
        self.policy.allows_filesystem()
    }

    fn console_write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.output.write_all(bytes)
    }

    fn console_flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }

    fn open_path(&self, path: &Path, mode: OpenMode) -> io::Result<File> {
        self.policy.fs().open(path, mode)
    }

    fn create_staged_path(
        &self,
        path: &Path,
        replace: bool,
    ) -> io::Result<(File, bn_rt::secure_fs::PrivateOutput)> {
        self.policy.fs().stage_output(path, replace)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.policy.fs().create_dir_all(path)
    }

    fn publish_private_path(
        &self,
        path: &Path,
        file: File,
        output: bn_rt::secure_fs::PrivateOutput,
    ) -> io::Result<()> {
        self.policy.fs().publish_private_output(path, file, output)
    }

    fn authorize_path(&self, path: &Path, write: bool) -> io::Result<()> {
        use bn_rt::FsEntryPolicy as _;
        self.policy.fs().authorize(path, write)
    }

    fn ffi_path(&self, index: usize) -> Option<std::path::PathBuf> {
        self.policy.ffi_path(index).map(Path::to_owned)
    }

    fn program_directory(&self) -> Option<std::path::PathBuf> {
        self.policy.program_directory().map(Path::to_owned)
    }

    fn with_files<T>(&mut self, body: impl FnOnce(&mut HostFiles, &[u8]) -> T) -> T {
        let mut files = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        body(&mut files, &self.owner)
    }

    fn timestamp_ms(&mut self) -> i64 {
        self.timestamp_ms.unwrap_or_else(bn_rt::timestamp_ms)
    }

    fn take_invoker(&mut self) -> Option<Self::Invoker> {
        self.invoker.take()
    }

    fn restore_invoker(&mut self, invoker: Self::Invoker) {
        if self.invoker.is_none() {
            self.invoker = Some(invoker);
        }
    }

    fn arc_register(
        &mut self,
        class: String,
        address: u64,
        destructor: Option<BnLibraryDestructor>,
    ) -> u64 {
        self.arc.as_deref_mut().map_or(NO_OBJECT, |arc| {
            arc.register_library(Cow::Owned(class), address, destructor, Site::default())
                .bits()
        })
    }

    fn arc_resolve(&mut self, handle: u64, class: &str) -> Option<u64> {
        self.arc
            .as_deref()?
            .resolve_library(ObjectId::from_bits(handle), class)
    }

    fn arc_retain(&mut self, handle: u64) -> i32 {
        let Some(arc) = self.arc.as_deref_mut() else {
            return ARC_FAILED;
        };
        match arc.retain(ObjectId::from_bits(handle), Site::default()) {
            Ok(_) => ARC_OK,
            Err(_) => ARC_FAILED,
        }
    }

    fn borrowed_region_id(&self, parameter: u32) -> u64 {
        self.borrowed_regions
            .iter()
            .find(|(index, _)| *index == parameter as usize)
            .map_or(NO_OBJECT, |(_, id)| id.bits())
    }

    fn arc_release(&mut self, handle: u64) -> ArcRelease {
        let id = ObjectId::from_bits(handle);
        let Some(arc) = self.arc.as_deref_mut() else {
            return ArcRelease::Done(ARC_FAILED);
        };
        match arc.release(id, Site::default()) {
            Err(_) => ArcRelease::Done(ARC_FAILED),
            Ok(false) => ArcRelease::Done(ARC_OK),
            Ok(true) => match arc.end_library_object(id) {
                Some((destructor, payload)) => ArcRelease::Destroy {
                    destructor,
                    payload,
                },
                None => ArcRelease::Done(ARC_OK),
            },
        }
    }

    fn arc_destroyed(&mut self, handle: u64) -> i32 {
        let Some(arc) = self.arc.as_deref_mut() else {
            return ARC_FAILED;
        };
        match arc.finish_destroy(ObjectId::from_bits(handle)) {
            Ok(()) => ARC_OK,
            Err(_) => ARC_FAILED,
        }
    }

    fn keep_error(&mut self, error: io::Error) {
        self.last_error = Some(error);
    }
}

#[allow(
    unsafe_code,
    reason = "drops heap-allocated AsyncTaskContext passed through C ABI"
)]
extern "C" fn drop_async_context(context: *mut c_void) {
    bn_rt::ffi_boundary_abi::guarded((), || {
        if context.is_null() {
            return;
        }
        // SAFETY: `context` was created by `Box::into_raw(Box::new(AsyncTaskContext { .. }))`
        // and is dropped at most once when the task completes or is cancelled.
        drop(unsafe { Box::from_raw(context.cast::<AsyncTaskContext>()) });
    });
}

#[allow(
    unsafe_code,
    reason = "drops a boxed CallbackContext when the library releases the callback"
)]
extern "C" fn drop_callback_context(context: *mut c_void) {
    bn_rt::ffi_boundary_abi::guarded((), || {
        if context.is_null() {
            return;
        }
        // SAFETY: `context` was created by `Box::into_raw(Box::new(CallbackContext { .. }))`.
        drop(unsafe { Box::from_raw(context.cast::<CallbackContext>()) });
    });
}

#[allow(
    unsafe_code,
    reason = "writes error payload to caller-owned BnCallbackError pointer"
)]
unsafe fn write_callback_error(
    out_error: *mut BnCallbackError,
    code: u32,
    message: &str,
    detail: Option<&bn_value::ErrorDetail>,
) {
    if out_error.is_null() {
        return;
    }
    let owned = |text: &str| bn_rt::string::c_string_from_bytes(text.as_bytes());
    let field = |read: fn(&bn_value::ErrorDetail) -> &str| {
        detail.map_or(std::ptr::null_mut(), |detail| owned(read(detail)))
    };
    let len = u32::try_from(message.len()).unwrap_or(u32::MAX);
    // SAFETY: caller guarantees `out_error` is valid for writes when non-null.
    unsafe {
        *out_error = BnCallbackError {
            code,
            message: owned(message),
            message_length: len,
            domain: field(|detail| &detail.domain),
            operation: field(|detail| &detail.operation),
            cause: field(|detail| &detail.cause),
        };
    };
}

/// A library callback or task failed (`BnCallback` status).
const CALLBACK_FAILED: u32 = 1;

#[allow(
    unsafe_code,
    reason = "writes the outcome of an interpreter callback to caller-owned C ABI pointers"
)]
fn write_callback_outcome(
    outcome: bn_value::Value,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> u32 {
    match outcome {
        bn_value::Value::Error {
            code,
            message,
            detail,
        } => {
            // SAFETY: `out_error` is checked non-null inside `write_callback_error`.
            unsafe {
                write_callback_error(
                    out_error,
                    u32::try_from(code).unwrap_or(1),
                    &message,
                    detail.as_deref(),
                );
            }
            1
        }
        value => {
            if !out_result.is_null() {
                let packed = pack_callback_value(&value);
                // SAFETY: `out_result` was checked non-null and is owned by the caller.
                unsafe { *out_result = packed };
            }
            0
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
    // A panic fails the task as a compiled task's panic does.
    bn_rt::ffi_boundary_abi::guarded(bn_rt::task_abi::STATUS_TASK_FAILED.cast_unsigned(), || {
        if context.is_null() {
            return CALLBACK_FAILED;
        }
        // SAFETY: `context` is a live `AsyncTaskContext` owned by the worker closure
        // until `drop_async_context` runs after this call returns.
        let task_ctx = unsafe { &*context.cast::<AsyncTaskContext>() };
        match run_async_task(task_ctx) {
            Ok(crate::Flow::Stop(code)) => bn_rt::task_abi::bn_rt_task_stopped(
                out_error,
                i32::try_from(code).unwrap_or(i32::MAX),
            ),
            Ok(crate::Flow::Return(Some(bn_value::Value::Error {
                code,
                message,
                detail,
            }))) => {
                // SAFETY: the core runtime provides a writable error slot, or null.
                unsafe {
                    write_callback_error(
                        out_error,
                        code.cast_unsigned(),
                        bn_abi::report_prefix(&message),
                        detail.as_deref(),
                    );
                };
                CALLBACK_FAILED
            }
            Ok(crate::Flow::Return(value)) => write_callback_outcome(
                value.unwrap_or(bn_value::Value::Null),
                out_result,
                out_error,
            ),
            Err(cause) => bn_rt::task_abi::write_task_failure(out_error, &cause),
        }
    })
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
    bn_rt::ffi_boundary_abi::guarded(CALLBACK_FAILED, || {
        if context.is_null() || bn_rt::trap_abi::refuses_callbacks() {
            return CALLBACK_FAILED;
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
                let Some((provider, kind)) =
                    task_ctx.handle_params.get(index).and_then(Option::as_ref)
                else {
                    return CALLBACK_FAILED;
                };
                // SAFETY: caller passes a handle payload when kind == Handle.
                let handle_id = unsafe { item.payload.handle };
                if handle_id == 0 {
                    return CALLBACK_FAILED;
                }
                let qualified = format!("{provider}.{kind}");
                if let Some(address) = resolve_callback_handle(handle_id, &qualified) {
                    resolved_args.push(crate::CallbackArgument::LibraryHandle {
                        provider: provider.clone(),
                        kind: kind.clone(),
                        address,
                    });
                } else {
                    resolved_args.push(crate::CallbackArgument::OpaqueHandle {
                        provider: provider.clone(),
                        kind: kind.clone(),
                        id: handle_id,
                    });
                }
            } else {
                resolved_args.push(crate::CallbackArgument::Value(unpack_callback_value(item)));
            }
        }
        match run_library_callback(task_ctx, resolved_args) {
            Ok(crate::Flow::Stop(code)) => bn_rt::task_abi::bn_rt_task_stopped(
                out_error,
                i32::try_from(code).unwrap_or(i32::MAX),
            ),
            Ok(crate::Flow::Return(value)) => write_callback_outcome(
                value.unwrap_or(bn_value::Value::Null),
                out_result,
                out_error,
            ),
            Err(cause) => bn_rt::task_abi::write_task_failure(out_error, &cause),
        }
    })
}

/// Builds a [`BnCallback`] that executes `task` in an isolated interpreter on
/// a worker thread. A library object among the arguments, alive in `arc`, is
/// held until the task ends or is cancelled.
#[must_use]
pub(crate) fn build_async_callback(
    module: bn_ir::ValidatedModule,
    task: String,
    arguments: Vec<bn_value::Value>,
    arc: &ArcCore,
    host: crate::HostEnv,
    output_sink: Option<crate::task_output::TaskOutput>,
    library_origin: Option<(usize, bn_source::Span)>,
) -> BnCallback {
    let shares = arguments
        .iter()
        .map(|argument| match argument {
            bn_value::Value::LibraryHandle { id, .. } => {
                arc.share_library(ObjectId::from_bits(*id))
            }
            _ => None,
        })
        .collect();
    let context = Box::into_raw(Box::new(AsyncTaskContext {
        module,
        task,
        arguments,
        shares,
        host,
        output_sink,
        library_origin,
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
    module: bn_ir::ValidatedModule,
    task: String,
    host: crate::HostEnv,
    output_sink: Option<crate::task_output::TaskOutput>,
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

pub(crate) fn unpack_callback_value(value: &BnCallbackValue) -> bn_value::Value {
    let (kind, bits, ptr) = value.unpack_bits();
    unpack_callback_result(kind, bits, ptr)
}

#[allow(
    unsafe_code,
    reason = "invokes a dynamically loaded symbol whose signature was verified via bn-interface-2 hash"
)]
pub(crate) fn invoke_dynamic_symbol(
    ptr: bn_native_loader::SymbolPtr,
    ctx: &bn_ctx,
    args: &[bn_abi::thunk::Argument],
    result: bn_abi::thunk::ResultShape,
) -> Result<bn_abi::thunk::Value, bn_abi::thunk::Failure> {
    // SAFETY: `NativeProvider::load_dynamic` verified the provider's 32-byte
    // `bn-interface-2` hash against the descriptor, and arguments were marshalled
    // against that descriptor's exact parameter and result shapes.
    unsafe { bn_native_loader::call_symbol(ptr, ctx, args, result) }
}

#[cfg(test)]
#[path = "library_call_tests.rs"]
mod tests;
