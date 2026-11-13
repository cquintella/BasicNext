// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Stable C ABI for `BNLog` loggers used by compiled programs (bnlog.md,
//! "API (0.6.5)"). The logger is the shared core (`bn_core_log`). A thunk
//! receives a `STRUCT` as one pointer and passes that struct's fields, in
//! declaration order, to the export. A failure records its `Error` and
//! returns its code.
#![allow(unsafe_code)]

mod fixture;
mod host;
pub(crate) mod thunks;

use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bn_abi::bn_ctx;
use bn_core_log::{
    Apache, Event, FieldMap, Level, LogFailure, Logger, Operation, TIMEOUT_MAX_MS,
    http_client_access,
};

pub(crate) const BN_LOG_OK: i32 = 0;

/// Runs one export. A panic is recorded on this call's report as
/// `UNAVAILABLE` and does not leave the export.
fn guard(context: *const bn_ctx, body: impl FnOnce() -> i32) -> i32 {
    begin_call(context);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => failed(
            context,
            operation("op.logger.panic"),
            &LogFailure::Unavailable(operation("error.panic.cause")),
        ),
    }
}

/// Drops the previous call's report. A `bn_report_set` that writes nothing
/// then leaves code `0`, so adopt does not copy that older failure.
fn begin_call(ctx: *const bn_ctx) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` is non-null. The caller keeps its report alive for this call.
    let report = unsafe { (*ctx).report };
    bn_abi::bn_report_clear(report);
}

fn report_text(text: &str) -> Option<std::ffi::CString> {
    std::ffi::CString::new(text).ok()
}

fn failed(ctx: *const bn_ctx, operation: &str, failure: &LogFailure) -> i32 {
    if let (Some(operation_text), Some(message), Some(cause)) = (
        report_text(operation),
        report_text(&failure.message()),
        report_text(&failure.cause()),
    ) {
        let _status = bn_abi::bn_report_set(
            ctx,
            failure.code(),
            operation_text.as_ptr(),
            message.as_ptr(),
            cause.as_ptr(),
        );
    }
    crate::set_error_report(
        failure.code(),
        operation,
        failure.message(),
        failure.cause(),
    );
    failure.code()
}

fn operation(key: &str) -> &'static str {
    bn_core_log::catalog::text(key)
}

fn require_sink(ctx: *const bn_ctx, operation: &str) -> Result<host::HostSink, i32> {
    host::sink(ctx).ok_or_else(|| failed(ctx, operation, &LogFailure::InvalidHandle))
}

/// One logger and how many bindings hold it. The `Arc` is what another
/// library on another thread writes through (`BNWeb` access log).
type HeldLogger = (Arc<Mutex<Logger>>, usize);

/// The loggers of the module copy that runs on this thread
/// (`bn_core_copy`): a task's close their destinations when the task ends.
struct Registry {
    next: AtomicU64,
    /// Each logger with the number of bindings that hold it.
    loggers: Mutex<HashMap<u64, HeldLogger>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(1),
            loggers: Mutex::new(HashMap::new()),
        }
    }
}

fn registry() -> std::sync::Arc<Registry> {
    bn_core_copy::table::<Registry>()
}

fn with_loggers<T>(body: impl FnOnce(&mut HashMap<u64, HeldLogger>) -> T) -> T {
    body(
        &mut registry()
            .loggers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// Runs `body` on the logger behind `handle`; an unknown handle is
/// `InvalidHandle`.
fn with_logger(
    ctx: *const bn_ctx,
    handle: u64,
    operation: &str,
    body: impl FnOnce(&mut Logger) -> Result<(), LogFailure>,
) -> i32 {
    let result = with_loggers(|loggers| {
        let Some((logger, _)) = loggers.get(&handle) else {
            return Err(LogFailure::InvalidHandle);
        };
        let mut guard = logger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        body(&mut guard)
    });
    result.map_or_else(|failure| failed(ctx, operation, &failure), |()| BN_LOG_OK)
}

/// A NUL-terminated C string; a null pointer, a text with no terminator
/// inside the report bound, or text that is not UTF-8 reads as `""`.
fn c_string(pointer: *const c_char) -> String {
    bn_abi::bounded_text(pointer).unwrap_or_default()
}

/// Header pairs from `name\nvalue\n` lines. A trailing name without a value is dropped.
fn header_pairs(blob: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut lines = blob.split('\n');
    while let Some(name) = lines.next() {
        let Some(value) = lines.next() else {
            break;
        };
        if name.is_empty() {
            continue;
        }
        pairs.push((name.to_owned(), value.to_owned()));
    }
    pairs
}

/// A BN string from emitted code; a null pointer reads as `""`.
fn text(pointer: *const c_char) -> String {
    // One contract: a STRING payload. Null, any other pointer and invalid
    // UTF-8 read as "", never as a guessed C string.
    crate::string::string_text(pointer).unwrap_or_default()
}

/// The fields of a `Log.Event` as emitted code passes them.
fn event_fields(
    service: *const c_char,
    request_id: *const c_char,
    route: *const c_char,
    user: *const c_char,
    detail: *const c_char,
    code: i64,
) -> FieldMap {
    Event {
        service: text(service),
        request_id: text(request_id),
        route: text(route),
        user: text(user),
        detail: text(detail),
        code,
    }
    .fields()
}

/// The fields of a `Log.Apache` as emitted code passes them.
#[allow(clippy::too_many_arguments)]
fn apache_fields(
    remote: *const c_char,
    method: *const c_char,
    path: *const c_char,
    protocol: *const c_char,
    status: i64,
    bytes: i64,
    referrer: *const c_char,
    agent: *const c_char,
) -> FieldMap {
    Apache {
        remote: text(remote),
        method: text(method),
        path: text(path),
        protocol: text(protocol),
        status,
        bytes,
        referrer: text(referrer),
        agent: text(agent),
    }
    .fields()
}

/// `Logger.New(label, format, destination)`: `out` receives the handle.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_new(
    ctx: *const bn_ctx,
    label: *const c_char,
    format: *const c_char,
    destination: *const c_char,
    out: *mut u64,
) -> i32 {
    guard(ctx, || {
        let op = Operation::New.name();
        if out.is_null() {
            return failed(ctx, op, &LogFailure::InvalidHandle);
        }
        let sink = match require_sink(ctx, op) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        let opened = Logger::open(
            &text(label),
            &text(format),
            &text(destination),
            host::imports(&sink),
            &sink,
        );
        match opened {
            Ok(logger) => {
                let handle = registry().next.fetch_add(1, Ordering::Relaxed);
                with_loggers(|loggers| {
                    loggers.insert(handle, (Arc::new(Mutex::new(logger)), 1));
                });
                // SAFETY: `out` was checked non-null; emitted code passes a
                // writable `i64` slot.
                unsafe { out.write(handle) };
                BN_LOG_OK
            }
            Err(failure) => failed(ctx, op, &failure),
        }
    })
}

/// `Logger.Error` … `Logger.Silly`: one record at `level` (`0..6`).
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_write(
    ctx: *const bn_ctx,
    handle: u64,
    level: i64,
    message: *const c_char,
    service: *const c_char,
    request_id: *const c_char,
    route: *const c_char,
    user: *const c_char,
    detail: *const c_char,
    code: i64,
) -> i32 {
    guard(ctx, || {
        let Some(level) = Level::from_i64(level) else {
            return failed(
                ctx,
                operation("op.logger.info"),
                &LogFailure::OutOfRange {
                    what: operation("what.level"),
                    value: i128::from(level),
                    min: Level::Error as i128,
                    max: Level::Silly as i128,
                },
            );
        };
        let event = event_fields(service, request_id, route, user, detail, code);
        let message = text(message);
        let operation = level.operation();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        with_logger(ctx, handle, operation, |logger| {
            logger.write_event(&sink, level, &message, &event)
        })
    })
}

/// One export per level member (`Logger.Info` → `bn_rt_log_logger_info`),
/// so its binding record names the member's symbol and the core passes no
/// level: the `Event` argument crosses as its fields, in declaration order.
macro_rules! level_exports {
    ($(($symbol:ident, $level:expr)),+ $(,)?) => {
        $(
            #[allow(clippy::too_many_arguments)]
            #[unsafe(no_mangle)]
            pub extern "C" fn $symbol(
                ctx: *const bn_ctx,
                handle: u64,
                message: *const c_char,
                service: *const c_char,
                request_id: *const c_char,
                route: *const c_char,
                user: *const c_char,
                detail: *const c_char,
                code: i64,
            ) -> i32 {
                bn_rt_log_logger_write(
                    ctx,
                    handle,
                    $level as i64,
                    message,
                    service,
                    request_id,
                    route,
                    user,
                    detail,
                    code,
                )
            }
        )+
    };
}

level_exports!(
    (bn_rt_log_logger_error, Level::Error),
    (bn_rt_log_logger_warn, Level::Warn),
    (bn_rt_log_logger_info, Level::Info),
    (bn_rt_log_logger_http, Level::Http),
    (bn_rt_log_logger_verbose, Level::Verbose),
    (bn_rt_log_logger_debug, Level::Debug),
    (bn_rt_log_logger_silly, Level::Silly),
);

/// `Logger.Access`: one access record.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_access(
    ctx: *const bn_ctx,
    handle: u64,
    remote: *const c_char,
    method: *const c_char,
    path: *const c_char,
    protocol: *const c_char,
    status: i64,
    bytes: i64,
    referrer: *const c_char,
    agent: *const c_char,
) -> i32 {
    guard(ctx, || {
        let request = apache_fields(
            remote, method, path, protocol, status, bytes, referrer, agent,
        );
        let operation = Operation::Access.name();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        with_logger(ctx, handle, operation, |logger| {
            logger.write_access(&sink, &request)
        })
    })
}

/// One HTTP client access record. `headers` is `name\nvalue\n` pairs.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_client_access(
    ctx: *const bn_ctx,
    handle: u64,
    method: *const c_char,
    url: *const c_char,
    status: i64,
    bytes: i64,
    duration_ms: i64,
    headers: *const c_char,
) -> i32 {
    guard(ctx, || {
        let headers = header_pairs(&c_string(headers));
        let header_refs: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let operation = Operation::Access.name();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        let fields = http_client_access(
            &c_string(method),
            &c_string(url),
            status,
            bytes,
            duration_ms,
            &header_refs,
        );
        with_logger(ctx, handle, operation, |logger| {
            logger.write_access(&sink, &fields)
        })
    })
}

/// `Logger.SetLevel`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_set_level(ctx: *const bn_ctx, handle: u64, minimum: i64) -> i32 {
    guard(ctx, || {
        with_logger(ctx, handle, Operation::SetLevel.name(), |logger| {
            logger.set_level(i128::from(minimum))
        })
    })
}

/// `Logger.SetDefaults`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_set_defaults(
    ctx: *const bn_ctx,
    handle: u64,
    service: *const c_char,
    request_id: *const c_char,
    route: *const c_char,
    user: *const c_char,
    detail: *const c_char,
    code: i64,
) -> i32 {
    guard(ctx, || {
        let defaults = event_fields(service, request_id, route, user, detail, code);
        with_logger(ctx, handle, Operation::SetDefaults.name(), |logger| {
            logger.set_event_defaults(defaults)
        })
    })
}

/// `Logger.SetAccessDefaults`.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_set_access_defaults(
    ctx: *const bn_ctx,
    handle: u64,
    remote: *const c_char,
    method: *const c_char,
    path: *const c_char,
    protocol: *const c_char,
    status: i64,
    bytes: i64,
    referrer: *const c_char,
    agent: *const c_char,
) -> i32 {
    guard(ctx, || {
        let defaults = apache_fields(
            remote, method, path, protocol, status, bytes, referrer, agent,
        );
        with_logger(ctx, handle, Operation::SetAccessDefaults.name(), |logger| {
            logger.set_access_defaults(defaults)
        })
    })
}

/// `Logger.Flush`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_flush(ctx: *const bn_ctx, handle: u64, timeout_ms: i64) -> i32 {
    guard(ctx, || {
        let operation = Operation::Flush.name();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        with_logger(ctx, handle, operation, |logger| {
            logger.flush(&sink, i128::from(timeout_ms))
        })
    })
}

/// `Logger.Close`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_close(ctx: *const bn_ctx, handle: u64, timeout_ms: i64) -> i32 {
    guard(ctx, || {
        let operation = Operation::Close.name();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        with_logger(ctx, handle, operation, |logger| {
            logger.close(&sink, i128::from(timeout_ms))
        })
    })
}

/// One more binding holds the logger behind `handle` (a copy). Handle 0 is
/// the error case of `Logger OR Error`, which holds no logger.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_retain(ctx: *const bn_ctx, handle: u64) -> i32 {
    guard(ctx, || {
        if handle == 0 {
            return BN_LOG_OK;
        }
        let held = with_loggers(|loggers| {
            loggers
                .get_mut(&handle)
                .map(|(_, holders)| *holders += 1)
                .is_some()
        });
        if held {
            BN_LOG_OK
        } else {
            failed(ctx, Operation::Close.name(), &LogFailure::InvalidHandle)
        }
    })
}

/// One binding fewer holds the logger behind `handle`; the last one destroys
/// it, flushing and closing its destination (records are written when
/// received). Handle 0 holds no logger.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_delete(ctx: *const bn_ctx, handle: u64) -> i32 {
    guard(ctx, || {
        if handle == 0 {
            return BN_LOG_OK;
        }
        let operation = Operation::Close.name();
        let sink = match require_sink(ctx, operation) {
            Ok(sink) => sink,
            Err(status) => return status,
        };
        let destroyed = with_loggers(|loggers| {
            let (_, holders) = loggers.get_mut(&handle)?;
            *holders -= 1;
            if *holders == 0 {
                loggers.remove(&handle).map(|(logger, _)| logger)
            } else {
                None
            }
        });
        if let Some(logger) = destroyed {
            let mut locked = logger
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = locked.close(&sink, TIMEOUT_MAX_MS);
        }
        BN_LOG_OK
    })
}

/// The logger behind `handle` on this thread's copy, shared with the caller.
#[must_use]
pub fn shared_logger(handle: u64) -> Option<Arc<Mutex<Logger>>> {
    with_loggers(|loggers| loggers.get(&handle).map(|(logger, _)| Arc::clone(logger)))
}

/// One client access record through [`bn_rt_log_client_access`].
#[allow(clippy::too_many_arguments)]
pub fn client_access(
    ctx: &bn_ctx,
    handle: u64,
    method: &str,
    url: &str,
    status: i64,
    bytes: i64,
    duration_ms: i64,
    headers: &[(&str, &str)],
) -> i32 {
    let Ok(method) = std::ffi::CString::new(method) else {
        return BN_LOG_OK;
    };
    let Ok(url) = std::ffi::CString::new(url) else {
        return BN_LOG_OK;
    };
    let Ok(headers) = std::ffi::CString::new(header_blob(headers)) else {
        return BN_LOG_OK;
    };
    bn_rt_log_client_access(
        ctx,
        handle,
        method.as_ptr(),
        url.as_ptr(),
        status,
        bytes,
        duration_ms,
        headers.as_ptr(),
    )
}

/// One server access record: the fields `BNWeb` writes for a served request.
///
/// # Errors
///
/// The logger refused the record.
pub fn server_access(
    logger: &Logger,
    sink: &dyn bn_core_log::LogSink,
    method: &str,
    path: &str,
    status: u16,
    request_id: Option<&str>,
) -> Result<(), LogFailure> {
    let mut fields = FieldMap::new();
    fields.insert("http.method".to_owned(), method.to_owned());
    fields.insert("http.path".to_owned(), path.to_owned());
    fields.insert("http.status".to_owned(), status.to_string());
    if let Some(request_id) = request_id {
        fields.insert("request_id".to_owned(), request_id.to_owned());
    }
    logger.write_access(sink, &fields)
}

fn header_blob(headers: &[(&str, &str)]) -> String {
    let mut blob = String::new();
    for (name, value) in headers {
        if name.contains(['\n', '\r', '\0']) || value.contains(['\n', '\r', '\0']) {
            continue;
        }
        blob.push_str(name);
        blob.push('\n');
        blob.push_str(value);
        blob.push('\n');
    }
    blob
}

/// The library name a host registers. The core does not spell it.
#[must_use]
pub fn log_library_name() -> &'static str {
    bn_catalog::text("modules", "module.log")
}

/// The descriptor path a host reports when a thunk does not match.
#[must_use]
pub fn log_binding_path() -> &'static str {
    "modules/bn/BNLog.binding"
}

/// The descriptor this library's thunks were generated from.
#[must_use]
pub fn log_binding_text() -> &'static str {
    include_str!("../../../../modules/bn/BNLog.binding")
}

/// The panic a test raises inside an export. Production exports catch the
/// same way; this one only exists so the test can raise it.
#[cfg(test)]
#[allow(clippy::panic, reason = "the probe is the panic an export must catch")]
pub extern "C" fn bn_rt_log_panic_probe(ctx: *const bn_ctx) -> i32 {
    guard(ctx, || {
        panic!("log export");
    })
}

#[cfg(test)]
#[path = "abi_tests.rs"]
mod tests;
