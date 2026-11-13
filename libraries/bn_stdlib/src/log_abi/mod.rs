// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Stable C ABI for `BNLog` loggers used by compiled programs (bnlog.md,
//! "API (0.6.5)"). The logger is the shared core (`bn_core_log`); a record's
//! STRUCT arrives as its fields, in declaration order. A failure records its
//! `Error` and returns its code.
#![allow(unsafe_code)]

mod host;

use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use bn_abi::bn_ctx;
use bn_core_log::{
    Apache, Event, FieldMap, Level, LogFailure, Logger, Operation, TIMEOUT_MAX_MS,
    http_client_access,
};

pub(crate) const BN_LOG_OK: i32 = 0;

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

/// The loggers of the module copy that runs on this thread
/// (`bn_core_copy`): a task's close their destinations when the task ends.
struct Registry {
    next: AtomicU64,
    /// Each logger with the number of bindings that hold it.
    loggers: Mutex<HashMap<u64, (Logger, usize)>>,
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

fn with_loggers<T>(body: impl FnOnce(&mut HashMap<u64, (Logger, usize)>) -> T) -> T {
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
        loggers
            .get_mut(&handle)
            .ok_or(LogFailure::InvalidHandle)
            .and_then(|(logger, _)| body(logger))
    });
    result.map_or_else(|failure| failed(ctx, operation, &failure), |()| BN_LOG_OK)
}

/// A NUL-terminated C string; a null pointer or a text with no terminator
/// inside the report bound reads as `""`.
fn c_string(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let bytes = pointer.cast::<u8>();
    let mut owned = Vec::new();
    for index in 0..=bn_abi::MAX_REPORT_TEXT_BYTES {
        let byte = read_c_byte(bytes, index);
        if byte == 0 {
            return String::from_utf8_lossy(&owned).into_owned();
        }
        owned.push(byte);
    }
    String::new()
}

/// One byte at `index`. `index` is at most `MAX_REPORT_TEXT_BYTES`.
fn read_c_byte(bytes: *const u8, index: usize) -> u8 {
    // SAFETY: the caller passes a non-null string and an index inside the bound.
    let at = unsafe { bytes.add(index) };
    // SAFETY: one byte at that index. The scan does not read any further.
    unsafe { at.read() }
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
    begin_call(ctx);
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
            with_loggers(|loggers| loggers.insert(handle, (logger, 1)));
            // SAFETY: `out` was checked non-null; emitted code passes a
            // writable `i64` slot.
            unsafe { out.write(handle) };
            BN_LOG_OK
        }
        Err(failure) => failed(ctx, op, &failure),
    }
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
    begin_call(ctx);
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
    begin_call(ctx);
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
    begin_call(ctx);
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
}

/// `Logger.SetLevel`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_set_level(ctx: *const bn_ctx, handle: u64, minimum: i64) -> i32 {
    begin_call(ctx);
    with_logger(ctx, handle, Operation::SetLevel.name(), |logger| {
        logger.set_level(i128::from(minimum))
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
    begin_call(ctx);
    let defaults = event_fields(service, request_id, route, user, detail, code);
    with_logger(ctx, handle, Operation::SetDefaults.name(), |logger| {
        logger.set_event_defaults(defaults)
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
    begin_call(ctx);
    let defaults = apache_fields(
        remote, method, path, protocol, status, bytes, referrer, agent,
    );
    with_logger(ctx, handle, Operation::SetAccessDefaults.name(), |logger| {
        logger.set_access_defaults(defaults)
    })
}

/// `Logger.Flush`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_flush(ctx: *const bn_ctx, handle: u64, timeout_ms: i64) -> i32 {
    begin_call(ctx);
    let operation = Operation::Flush.name();
    let sink = match require_sink(ctx, operation) {
        Ok(sink) => sink,
        Err(status) => return status,
    };
    with_logger(ctx, handle, operation, |logger| {
        logger.flush(&sink, i128::from(timeout_ms))
    })
}

/// `Logger.Close`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_close(ctx: *const bn_ctx, handle: u64, timeout_ms: i64) -> i32 {
    begin_call(ctx);
    let operation = Operation::Close.name();
    let sink = match require_sink(ctx, operation) {
        Ok(sink) => sink,
        Err(status) => return status,
    };
    with_logger(ctx, handle, operation, |logger| {
        logger.close(&sink, i128::from(timeout_ms))
    })
}

/// One more binding holds the logger behind `handle` (a copy). Handle 0 is
/// the error case of `Logger OR Error`, which holds no logger.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_retain(ctx: *const bn_ctx, handle: u64) -> i32 {
    begin_call(ctx);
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
}

/// One binding fewer holds the logger behind `handle`; the last one destroys
/// it, flushing and closing its destination (records are written when
/// received). Handle 0 holds no logger.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_log_logger_delete(ctx: *const bn_ctx, handle: u64) -> i32 {
    begin_call(ctx);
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
    if let Some(mut logger) = destroyed {
        let _ = logger.close(&sink, TIMEOUT_MAX_MS);
    }
    BN_LOG_OK
}

#[cfg(test)]
#[path = "abi_tests.rs"]
mod tests;
