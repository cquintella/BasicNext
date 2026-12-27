// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Core bounded multitasking runtime for queue-less `ASYNC` / `AWAIT`.
//!
//! Runs each submitted task on an isolated module copy (`bn_copy_abi::run`)
//! with its own ARC core (`crate::arc_abi::run_in_fresh_core`) and returns an
//! ARC-managed `Task` handle.

use crate::arc_abi::{bn_rt_arc_register_library, bn_rt_arc_resolve_library};
use crate::string::{bn_rt_str_release, bn_rt_str_retain};
use bn_abi::callback::{
    BnCallbackDropFn, BnCallbackError, BnCallbackFn, BnCallbackValue, BnCallbackValueKind,
};
use bn_abi::{bn_ctx, report_failure};
use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

pub const CORE_TASK_ARC_CLASS: &CStr = c"Task";

const CORE_TASK_WORKERS: usize = 8;
const CORE_TASK_MAX_PENDING: usize = 256;
pub(crate) const CORE_TASK_MAX_ARGUMENTS: u32 = 8;
const CORE_TASK_TIMEOUT_MIN_MS: i64 = 1;
const CORE_TASK_TIMEOUT_MAX_MS: i64 = 60_000;

const STATUS_OK: i32 = 0;
pub const STATUS_INVALID_ARGUMENT: i32 = 1;
/// `Error.Operation` of a failure of `AWAIT` itself.
pub const OPERATION_AWAIT: &str = "AWAIT";
const STATUS_TIMEOUT: i32 = 2;
const STATUS_SATURATED: i32 = 4;
/// A task failed: its body reported an error or panicked.
pub const STATUS_TASK_FAILED: i32 = 6;
const STATUS_INVALID_HANDLE: i32 = 7;

/// `Error.Code` of an `AWAIT` whose task ran `STOP` (0.7.md, "`STOP`").
pub const STATUS_STOPPED: i32 = 9;

/// `Error.Message` of an `AWAIT` whose task ran `STOP code`, the same on
/// both backends.
#[must_use]
pub fn stopped_message(code: i32) -> String {
    bn_catalog::fill("frontend", "msg.core_task_stopped", &[("code", &code)])
}

/// Writes the outcome of a run a diagnostic ended to `out_error` and returns the
/// failing status its trampoline returns: `TASK_FAILED`, which no returned
/// `Error` gives as a status. `Cause` is the diagnostic's code and message.
/// `bnc`'s trampoline calls it, and `bni`'s through [`write_task_failure`].
#[allow(unsafe_code, reason = "C ABI export writing a caller-owned error cell")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_failed(out_error: *mut BnCallbackError) -> u32 {
    let text = crate::trap_abi::take_ended().unwrap_or_default();
    write_task_failure(out_error, &crate::trap_abi::diagnostic_cause(&text))
}

/// [`bn_rt_task_failed`] for a run whose diagnostic has `cause`.
#[allow(unsafe_code, reason = "writes a caller-owned error cell")]
pub fn write_task_failure(out_error: *mut BnCallbackError, cause: &str) -> u32 {
    if !out_error.is_null() && out_error.is_aligned() {
        let text =
            |text: &str| crate::string::c_string_from_bytes(bn_abi::report_prefix(text).as_bytes());
        // SAFETY: `out_error` is non-null, aligned and the trampoline's writable error cell.
        unsafe {
            *out_error = BnCallbackError {
                code: STATUS_TASK_FAILED.cast_unsigned(),
                cause: text(cause),
                ..BnCallbackError::empty()
            };
        }
    }
    STATUS_TASK_FAILED.cast_unsigned()
}

/// Writes the `STOPPED` outcome of a task that ran `STOP code` to
/// `out_error` and returns the failing status a task trampoline returns.
/// `bnc`'s trampoline calls it where the task's `$stopping` flag is set.
#[allow(unsafe_code, reason = "C ABI export writing a caller-owned error cell")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_stopped(out_error: *mut BnCallbackError, code: i32) -> u32 {
    if !out_error.is_null() {
        let message = stopped_message(code);
        let text = crate::string::c_string_from_bytes(message.as_bytes());
        let length = if text.is_null() {
            0
        } else {
            u32::try_from(message.len()).unwrap_or(u32::MAX)
        };
        // SAFETY: `out_error` is non-null and the trampoline's writable error cell.
        unsafe {
            *out_error = BnCallbackError {
                code: STATUS_STOPPED.cast_unsigned(),
                message: text,
                message_length: length,
                ..BnCallbackError::empty()
            };
        }
    }
    STATUS_STOPPED.cast_unsigned()
}

#[derive(Clone, Copy, Debug)]
struct SendValue(BnCallbackValue);

#[allow(
    unsafe_code,
    reason = "BnCallbackValue carries scalar bits or atomic-refcounted BN string pointers across worker and caller threads"
)]
// SAFETY: `BnCallbackValue` holds scalar values, handles, or retained BN string pointers
// whose refcounts are atomic in `bn_rt::string`.
unsafe impl Send for SendValue {}

#[derive(Clone, Copy, Debug)]
struct SendError(BnCallbackError);

#[allow(
    unsafe_code,
    reason = "BnCallbackError.message is null or a BN string or Error record, both atomically refcounted"
)]
// SAFETY: `BnCallbackError.message` is null, an `Error` record (`bn_rt::error_abi`) or an
// immutable BN string buffer; both are atomically refcounted, and the record registry is a
// global lock, so a reference may be released on any thread.
unsafe impl Send for SendError {}

struct ContextGuard {
    context: *mut c_void,
    drop_fn: BnCallbackDropFn,
}

#[allow(
    unsafe_code,
    reason = "exclusive ownership of callback context and its drop hook transfers to the worker thread"
)]
// SAFETY: ownership of `context` and its `drop_fn` transfers to the worker thread.
unsafe impl Send for ContextGuard {}

impl Drop for ContextGuard {
    fn drop(&mut self) {
        if let Some(drop_fn) = self.drop_fn {
            drop_fn(self.context);
        }
    }
}

/// Where a core task is: Pending in the queue, Running on a worker, then one
/// terminal state, published once: Completed, Failed (it returned an `Error`, or
/// panicked), Interrupted (a run-time diagnostic ended it) or Stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TaskState {
    Pending,
    Running,
    Completed,
    Failed,
    Interrupted,
    Stopped,
}

impl TaskState {
    const fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

/// The BN string a task result holds, if any.
#[allow(
    unsafe_code,
    reason = "reads the string pointer of a String callback value"
)]
fn result_string(value: &BnCallbackValue) -> *mut c_char {
    if value.kind != BnCallbackValueKind::String {
        return std::ptr::null_mut();
    }
    // SAFETY: when kind is String, `payload.bytes.data` is a BN string pointer.
    unsafe { value.payload.bytes.data }
        .cast::<c_char>()
        .cast_mut()
}

/// Releases the one reference a task holds on its string result and its
/// error texts (BN strings or an `Error` record; both are refcounted).
fn release_owned(result: &BnCallbackValue, error: &BnCallbackError) {
    let text = result_string(result);
    if !text.is_null() {
        bn_rt_str_release(text);
    }
    for text in error.texts() {
        if !text.is_null() {
            bn_rt_str_release(text);
        }
    }
}

/// Whether a task may hand `value` back: the task scalars only (`VOID`,
/// `BOOLEAN`, `INTEGER`, `FLOAT`, `STRING`).
fn is_task_scalar(value: &BnCallbackValue) -> bool {
    matches!(
        value.kind,
        BnCallbackValueKind::Null
            | BnCallbackValueKind::Boolean
            | BnCallbackValueKind::Integer
            | BnCallbackValueKind::Float
            | BnCallbackValueKind::String
    )
}

#[derive(Debug)]
struct TaskOutcome {
    state: TaskState,
    result: SendValue,
    error: SendError,
}

impl TaskOutcome {
    fn new() -> Self {
        Self {
            state: TaskState::Pending,
            result: SendValue(BnCallbackValue::null()),
            error: SendError(BnCallbackError::empty()),
        }
    }
}

impl Drop for TaskOutcome {
    fn drop(&mut self) {
        release_owned(&self.result.0, &self.error.0);
    }
}

/// The result and error slots a task writes. Until the job takes them for
/// publication they own what the task wrote, so a job that unwinds releases
/// it.
struct TaskSlots {
    result: BnCallbackValue,
    error: BnCallbackError,
}

impl TaskSlots {
    const fn new() -> Self {
        Self {
            result: BnCallbackValue::null(),
            error: BnCallbackError::empty(),
        }
    }

    const fn result_ptr(&mut self) -> *mut BnCallbackValue {
        &raw mut self.result
    }

    const fn error_ptr(&mut self) -> *mut BnCallbackError {
        &raw mut self.error
    }

    /// Hands what the task wrote to the caller; the slots are left empty.
    fn take(mut self) -> (BnCallbackValue, BnCallbackError) {
        (
            std::mem::replace(&mut self.result, BnCallbackValue::null()),
            std::mem::replace(&mut self.error, BnCallbackError::empty()),
        )
    }
}

impl Drop for TaskSlots {
    fn drop(&mut self) {
        if is_task_scalar(&self.result) {
            release_owned(&self.result, &self.error);
        } else if !self.error.message.is_null() {
            bn_rt_str_release(self.error.message);
        }
    }
}

#[derive(Debug)]
pub struct CoreTask {
    state: TaskCell,
}

/// The state of one task, shared by its job and its `Task` handle.
type TaskCell = Arc<(Mutex<TaskOutcome>, Condvar)>;

fn new_task_cell() -> TaskCell {
    Arc::new((Mutex::new(TaskOutcome::new()), Condvar::new()))
}

/// Held by a task's job: publishes exactly one terminal state and wakes every
/// waiter. A job that unwinds, or is dropped before it runs, publishes Failed
/// on drop, so no `AWAIT` waits for a state that never comes.
struct TaskPublisher {
    cell: TaskCell,
    published: std::cell::Cell<bool>,
}

impl TaskPublisher {
    const fn new(cell: TaskCell) -> Self {
        Self {
            cell,
            published: std::cell::Cell::new(false),
        }
    }

    /// Pending to Running.
    fn start(&self) {
        let mut outcome = self
            .cell
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if outcome.state == TaskState::Pending {
            outcome.state = TaskState::Running;
        }
    }

    /// Completed, or Failed when `error` holds a code.
    fn publish(self, result: BnCallbackValue, error: BnCallbackError) {
        self.finish(result, error, TaskState::Failed);
    }

    fn interrupt(self, result: BnCallbackValue, error: BnCallbackError) {
        self.finish(result, error, TaskState::Interrupted);
    }

    fn stop(self, result: BnCallbackValue, error: BnCallbackError) {
        self.finish(result, error, TaskState::Stopped);
    }

    fn finish(&self, mut result: BnCallbackValue, mut error: BnCallbackError, failure: TaskState) {
        if self.published.replace(true) {
            return;
        }
        if !is_task_scalar(&result) {
            // Outside the task contract: not adopted, never released here.
            result = BnCallbackValue::null();
            if error.code == 0 {
                error.code = STATUS_TASK_FAILED.cast_unsigned();
            }
        }
        let (lock, condvar) = &*self.cell;
        let mut outcome = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        outcome.result = SendValue(result);
        outcome.state = if error.code == 0 {
            TaskState::Completed
        } else {
            failure
        };
        outcome.error = SendError(error);
        condvar.notify_all();
    }
}

impl Drop for TaskPublisher {
    fn drop(&mut self) {
        let mut error = BnCallbackError::empty();
        error.code = STATUS_TASK_FAILED.cast_unsigned();
        self.finish(BnCallbackValue::null(), error, TaskState::Failed);
    }
}

/// Waits up to `timeout` for a terminal state; `None` when it did not come.
fn wait_terminal(cell: &TaskCell, timeout: Duration) -> Option<TaskState> {
    let (lock, condvar) = &**cell;
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (guard, _) = condvar
        .wait_timeout_while(guard, timeout, |outcome| !outcome.state.is_terminal())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.state.is_terminal().then_some(guard.state)
}

type Job = Box<dyn FnOnce() + Send + 'static>;

struct CoreTaskPool {
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    /// Workers that started; a pool with none refuses every task.
    workers: usize,
}

impl CoreTaskPool {
    fn new() -> Self {
        Self::with_workers(CORE_TASK_WORKERS)
    }

    fn with_workers(count: usize) -> Self {
        let queue = Arc::new((Mutex::new(VecDeque::<Job>::new()), Condvar::new()));
        let mut workers = 0;
        for index in 0..count {
            let worker_queue = Arc::clone(&queue);
            let started = std::thread::Builder::new()
                .name(format!("bn-core-task-{index}"))
                .spawn(move || {
                    for _ in 0..usize::MAX {
                        let job = {
                            let (lock, condvar) = &*worker_queue;
                            let mut guard = lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            while guard.is_empty() {
                                guard = condvar
                                    .wait(guard)
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                            }
                            guard.pop_front()
                        };
                        if let Some(job) = job {
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                        }
                    }
                });
            if started.is_ok() {
                workers += 1;
            }
        }
        Self { queue, workers }
    }

    fn try_submit(&self, job: Job) -> Result<(), i32> {
        if self.workers == 0 {
            return Err(STATUS_TASK_FAILED);
        }
        let (lock, condvar) = &*self.queue;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= CORE_TASK_MAX_PENDING {
            return Err(STATUS_SATURATED);
        }
        guard.push_back(job);
        condvar.notify_one();
        Ok(())
    }
}

fn core_pool() -> &'static CoreTaskPool {
    static POOL: OnceLock<CoreTaskPool> = OnceLock::new();
    POOL.get_or_init(CoreTaskPool::new)
}

#[allow(
    unsafe_code,
    reason = "ARC destructor reclaiming a heap-allocated CoreTask payload"
)]
extern "C" fn bn_rt_core_task_destroy(payload: *mut c_void) {
    if payload.is_null() {
        return;
    }
    // SAFETY: `payload` was allocated via `Box::into_raw(Box::new(CoreTask { ... }))`.
    drop(unsafe { Box::from_raw(payload.cast::<CoreTask>()) });
}

struct ArgsGuard(Vec<SendValue>);

impl Drop for ArgsGuard {
    fn drop(&mut self) {
        release_string_args(&self.0);
    }
}

#[allow(
    unsafe_code,
    reason = "retains BN string arguments stored in BnCallbackValue union payloads"
)]
fn retain_string_args(args: &[SendValue]) {
    for arg in args {
        if arg.0.kind == BnCallbackValueKind::String {
            // SAFETY: compiled callers pass a valid BN string pointer in `payload.bytes.data`.
            let ptr = unsafe { arg.0.payload.bytes.data.cast::<c_char>().cast_mut() };
            if !ptr.is_null() {
                bn_rt_str_retain(ptr);
            }
        }
    }
}

#[allow(
    unsafe_code,
    reason = "releases BN string arguments retained by retain_string_args"
)]
fn release_string_args(args: &[SendValue]) {
    for arg in args {
        if arg.0.kind == BnCallbackValueKind::String {
            // SAFETY: retained by `retain_string_args` during submission.
            let ptr = unsafe { arg.0.payload.bytes.data.cast::<c_char>().cast_mut() };
            if !ptr.is_null() {
                bn_rt_str_release(ptr);
            }
        }
    }
}

fn record_error(ctx: *const bn_ctx, code: i32, operation: &str, message: &str) -> i32 {
    report_failure(ctx, code, operation, message, message)
}

#[allow(
    unsafe_code,
    reason = "registers a CoreTask payload in the active bn_ctx host ARC table or thread-local ARC core"
)]
fn register_task_handle(ctx: *const bn_ctx, boxed: *mut c_void) -> u64 {
    if !ctx.is_null() {
        // SAFETY: `ctx` is non-null and provided by the caller (`LibraryCall` or `bn_abi_program_context`).
        let ctx_ref = unsafe { &*ctx };
        let (host, host_context) = (ctx_ref.host, ctx_ref.host_context);
        if !host.is_null() {
            // SAFETY: `host` is valid for the duration of the call.
            let arc_register = unsafe { (*host).arc_register };
            return arc_register(
                host_context,
                CORE_TASK_ARC_CLASS.as_ptr(),
                boxed,
                Some(bn_rt_core_task_destroy),
            );
        }
    }
    bn_rt_arc_register_library(
        CORE_TASK_ARC_CLASS.as_ptr(),
        boxed,
        Some(bn_rt_core_task_destroy),
    )
}

#[allow(
    unsafe_code,
    reason = "resolves a CoreTask handle through the active bn_ctx host ARC table or thread-local ARC core"
)]
fn resolve_task_handle(ctx: *const bn_ctx, task_handle: u64) -> *mut c_void {
    if !ctx.is_null() {
        // SAFETY: `ctx` is non-null and provided by the caller.
        let ctx_ref = unsafe { &*ctx };
        let (host, host_context) = (ctx_ref.host, ctx_ref.host_context);
        if !host.is_null() {
            // SAFETY: `host` is valid for the duration of the call.
            let arc_resolve = unsafe { (*host).arc_resolve };
            return arc_resolve(host_context, task_handle, CORE_TASK_ARC_CLASS.as_ptr());
        }
    }
    bn_rt_arc_resolve_library(task_handle, CORE_TASK_ARC_CLASS.as_ptr())
}

/// Submits a core `ASYNC Fn(args)` task to the bounded core worker pool and
/// writes the new ARC-managed `Task` handle to `out_task`.
#[allow(
    unsafe_code,
    reason = "bn_rt C ABI export for core ASYNC task submission"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_core_async_submit(
    ctx: *const bn_ctx,
    task: Option<BnCallbackFn>,
    context: *mut c_void,
    drop_context: BnCallbackDropFn,
    arguments: *const BnCallbackValue,
    argument_count: u32,
    out_task: *mut u64,
) -> i32 {
    const OPERATION: &str = "ASYNC";
    crate::console::forward_task_output_at_exit();
    let guard = ContextGuard {
        context,
        drop_fn: drop_context,
    };
    if out_task.is_null()
        || !out_task.is_aligned()
        || task.is_none()
        || argument_count > CORE_TASK_MAX_ARGUMENTS
        || (argument_count > 0 && (arguments.is_null() || !arguments.is_aligned()))
    {
        return record_error(
            ctx,
            STATUS_INVALID_ARGUMENT,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_invalid_args"),
        );
    }
    let Some(task_fn) = task else {
        return record_error(
            ctx,
            STATUS_INVALID_ARGUMENT,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_missing_entry"),
        );
    };
    let args: Vec<SendValue> = if argument_count == 0 {
        Vec::new()
    } else {
        // SAFETY: `arguments` is non-null and holds `argument_count` items for the duration of this call.
        unsafe { std::slice::from_raw_parts(arguments, argument_count as usize) }
            .iter()
            .copied()
            .map(SendValue)
            .collect()
    };
    retain_string_args(&args);
    let args_guard = ArgsGuard(args);

    let state = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&state));

    let submit_res = core_pool().try_submit(Box::new(move || {
        publisher.start();
        let context_guard = guard;
        let args_guard = args_guard;
        let mut slots = TaskSlots::new();
        let result = slots.result_ptr();
        let error = slots.error_ptr();
        // The task's output is handed to its caller before it is marked
        // done, so the `AWAIT` that sees it done forwards that output.
        let mut status = 0;
        crate::console::run_task_capturing(|| {
            status = bn_copy_abi::run(|| {
                crate::arc_abi::run_in_fresh_core(|| {
                    task_fn(
                        context_guard.context,
                        args_guard.0.as_ptr().cast::<BnCallbackValue>(),
                        u32::try_from(args_guard.0.len()).unwrap_or(u32::MAX),
                        result,
                        error,
                    )
                })
            });
        });
        drop(args_guard);
        let (result, mut error) = slots.take();
        if status != 0 && error.code == 0 {
            error.code = status;
        }
        if status == STATUS_STOPPED.cast_unsigned() {
            publisher.stop(result, error);
        } else if status == STATUS_TASK_FAILED.cast_unsigned() {
            publisher.interrupt(result, error);
        } else {
            publisher.publish(result, error);
        }
    }));

    if let Err(code) = submit_res {
        let key = if code == STATUS_SATURATED {
            "msg.core_task_saturated"
        } else {
            "msg.core_task_no_workers"
        };
        return record_error(ctx, code, OPERATION, bn_catalog::text("frontend", key));
    }

    let boxed = Box::into_raw(Box::new(CoreTask { state })).cast::<c_void>();
    let handle = register_task_handle(ctx, boxed);
    if handle == 0 {
        // SAFETY: registration failed, reclaim `boxed`.
        drop(unsafe { Box::from_raw(boxed.cast::<CoreTask>()) });
        return record_error(
            ctx,
            STATUS_TASK_FAILED,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_register_failed"),
        );
    }
    // SAFETY: `out_task` was checked non-null.
    unsafe { *out_task = handle };
    STATUS_OK
}

/// Gives the `AWAIT` caller its own reference to a string result.
fn retain_await_result(result: BnCallbackValue) {
    let text = result_string(&result);
    if !text.is_null() {
        bn_rt_str_retain(text);
    }
}

/// Awaits a core `Task` handle up to `timeout_ms` (`1..=60000`) and writes the
/// scalar `BnCallbackValue` result or `BnCallbackError`. On success the caller
/// owns one reference to a string result; on failure `out_result` is null and
/// `out_error.message` is borrowed from the task (the caller must not release
/// it).
#[allow(
    unsafe_code,
    reason = "bn_rt C ABI export for core AWAIT task synchronization"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_core_async_await(
    ctx: *const bn_ctx,
    task_handle: u64,
    timeout_ms: i64,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> i32 {
    bn_rt_core_async_await_typed(
        ctx,
        task_handle,
        timeout_ms,
        bn_types::task_result::DISCARD,
        out_result,
        out_error,
    )
}

/// As `bn_rt_core_async_await`, with the caller's scalar result tag.
#[allow(
    unsafe_code,
    reason = "passes compiler-owned ABI output slots to the checked await implementation"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_core_async_await_typed(
    ctx: *const bn_ctx,
    task_handle: u64,
    timeout_ms: i64,
    expected_tag: i32,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> i32 {
    crate::ffi_boundary_abi::guarded(STATUS_TASK_FAILED, || {
        await_result(
            ctx,
            task_handle,
            timeout_ms,
            expected_tag,
            out_result,
            out_error,
        )
    })
}

#[allow(unsafe_code, reason = "initializes optional caller-owned ABI slots")]
fn initialize_await_slots(
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> bool {
    if (!out_result.is_null() && !out_result.is_aligned())
        || (!out_error.is_null() && !out_error.is_aligned())
    {
        return false;
    }
    if !out_result.is_null() {
        // SAFETY: the caller provides a writable slot. It is non-null and aligned.
        unsafe { out_result.write(BnCallbackValue::null()) };
    }
    if !out_error.is_null() {
        // SAFETY: the caller provides a writable slot. It is non-null and aligned.
        unsafe { out_error.write(BnCallbackError::empty()) };
    }
    true
}

#[allow(
    unsafe_code,
    reason = "writes aligned ABI slots and resolves a live task through the ARC table"
)]
fn await_result(
    ctx: *const bn_ctx,
    task_handle: u64,
    timeout_ms: i64,
    expected_tag: i32,
    out_result: *mut BnCallbackValue,
    out_error: *mut BnCallbackError,
) -> i32 {
    const OPERATION: &str = OPERATION_AWAIT;
    if !initialize_await_slots(out_result, out_error) {
        return record_error(
            ctx,
            STATUS_INVALID_ARGUMENT,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_invalid_args"),
        );
    }
    if !(CORE_TASK_TIMEOUT_MIN_MS..=CORE_TASK_TIMEOUT_MAX_MS).contains(&timeout_ms) {
        return record_error(
            ctx,
            STATUS_INVALID_ARGUMENT,
            OPERATION,
            bn_catalog::text("frontend", "msg.await_timeout_range"),
        );
    }
    let payload = resolve_task_handle(ctx, task_handle);
    if payload.is_null() {
        return record_error(
            ctx,
            STATUS_INVALID_HANDLE,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_invalid_handle"),
        );
    }
    // SAFETY: `payload` is a live `CoreTask` owned by the ARC table for `task_handle`.
    let core_task = unsafe { &*payload.cast::<CoreTask>() };
    let state = Arc::clone(&core_task.state);
    if wait_terminal(&state, Duration::from_millis(timeout_ms.cast_unsigned())).is_none() {
        crate::console::forward_task_output();
        return record_error(
            ctx,
            STATUS_TIMEOUT,
            OPERATION,
            bn_catalog::text("frontend", "msg.await_timed_out"),
        );
    }
    let guard = state
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = guard.result.0;
    let error = guard.error.0;
    let state = guard.state;
    drop(guard);
    crate::console::forward_task_output();

    if error.code != 0 {
        if !out_error.is_null() {
            // SAFETY: this slot is non-null, aligned (checked at entry), and writable.
            unsafe { out_error.write(error) };
        }
        if state == TaskState::Interrupted {
            return report_failure(
                ctx,
                STATUS_TASK_FAILED,
                OPERATION,
                bn_catalog::text("frontend", "msg.core_task_failed"),
                crate::c_str(error.cause).unwrap_or(""),
            );
        }
        let (record_code, message) =
            crate::error_abi::code_and_message(error.message, i64::from(error.code.cast_signed()));
        let msg = if message.is_empty() {
            bn_catalog::text("frontend", "msg.core_task_failed").to_string()
        } else {
            message
        };
        if state == TaskState::Stopped {
            return record_error(ctx, STATUS_STOPPED, OPERATION, &msg);
        }
        // Preserve the text after an embedded NUL across the report's C strings.
        let msg = msg.replace('\0', "\\0");
        let cause = bn_catalog::fill(
            "frontend",
            "msg.core_task_failure_cause",
            &[("code", &record_code), ("message", &msg)],
        );
        return report_failure(
            ctx,
            STATUS_TASK_FAILED,
            OPERATION,
            bn_catalog::text("frontend", "msg.core_task_failed"),
            bn_abi::report_prefix(&cause),
        );
    }
    if expected_tag != bn_types::task_result::DISCARD && result.kind as i32 != expected_tag {
        let [message, cause] = await_type_texts();
        return report_failure(ctx, STATUS_INVALID_ARGUMENT, OPERATION, message, cause);
    }
    if !out_result.is_null() {
        retain_await_result(result);
        // SAFETY: this slot is non-null, aligned (checked at entry), and writable.
        unsafe { out_result.write(result) };
    }
    STATUS_OK
}

/// `status`, or the failure of an `AWAIT` whose result a library gave in a type
/// other than the program's (`0.7.md`, "Result type `T`"): `expected` is its
/// [`bn_types::task_result::expected_tag`]. The caller owns `result`, so a
/// refused `STRING` is released here and the slot left empty.
#[allow(
    unsafe_code,
    reason = "C ABI export reading and clearing the caller's result slot"
)]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_await_result_check(
    status: i32,
    result: *mut BnCallbackValue,
    expected: i32,
) -> i32 {
    crate::ffi_boundary_abi::guarded(STATUS_INVALID_ARGUMENT, || {
        if status != STATUS_OK
            || expected == bn_types::task_result::DISCARD
            || result.is_null()
            || !result.is_aligned()
        {
            return status;
        }
        // SAFETY: `result` is non-null and aligned, and a zero status means the library wrote it.
        let value = unsafe { result.read() };
        if value.kind as i32 == expected {
            return status;
        }
        let text = result_string(&value);
        if !text.is_null() {
            bn_rt_str_release(text);
        }
        // SAFETY: the slot is the caller's and writable.
        unsafe { result.write(BnCallbackValue::null()) };
        let [message, cause] = await_type_texts();
        crate::error_abi::set_forwarded_report(
            bn_types::error_codes::TASK_DOMAIN,
            STATUS_INVALID_ARGUMENT,
            OPERATION_AWAIT,
            message,
            cause,
        );
        STATUS_INVALID_ARGUMENT
    })
}

/// `Message` and `Cause` of an `AWAIT` into a type that is not the task's
/// (`0.7.md`, "Result type `T`"), in both backends.
#[must_use]
pub fn await_type_texts() -> [&'static str; 2] {
    ["msg.await_result_type", "msg.await_result_type_cause"]
        .map(|key| bn_catalog::text("frontend", key))
}

/// The library objects among the arguments of a compiled task, by position
/// (`0.7.md`, "Isolation and conformance"): the task's context. The submitting
/// thread packs it, the trampoline registers each object in the task's own ARC
/// core, and whoever runs or cancels the task drops it.
pub(crate) struct TaskShares {
    handles: Vec<Option<crate::arc::LibraryShare>>,
    site: *const c_char,
}

impl TaskShares {
    /// Shares the library objects the `count` cells at `arguments` name in this
    /// thread's ARC core; `None` for cells that cannot be read.
    #[allow(unsafe_code, reason = "reads the argument cells of a C ABI call")]
    pub(crate) fn of(arguments: *const BnCallbackValue, count: u32) -> Option<Self> {
        if count == 0 {
            return Some(Self {
                handles: Vec::new(),
                site: crate::trap_abi::current_library_call_site(),
            });
        }
        if arguments.is_null() || !arguments.is_aligned() || count > CORE_TASK_MAX_ARGUMENTS {
            return None;
        }
        // SAFETY: the caller passes `count` initialized cells that live for this call.
        let arguments = unsafe { std::slice::from_raw_parts(arguments, count as usize) };
        let shares = arguments
            .iter()
            .map(|argument| {
                if argument.kind != BnCallbackValueKind::Handle {
                    return None;
                }
                // SAFETY: a `Handle` cell holds an integer payload.
                let id = unsafe { argument.payload.integer };
                crate::arc_abi::share_library(id.cast_unsigned())
            })
            .collect();
        Some(Self {
            handles: shares,
            site: crate::trap_abi::current_library_call_site(),
        })
    }

    /// Registers the object of argument `index` in this thread's ARC core: its
    /// id there, or `None` when the argument named no live object.
    pub(crate) fn adopt(&self, index: u32) -> Option<u64> {
        let share = self.handles.get(index as usize)?.as_ref()?;
        Some(crate::arc_abi::adopt_library(share))
    }
}

/// Shares the library objects named by the `count` arguments at `arguments`
/// from this thread's ARC core: the context of the task, or null for
/// arguments that cannot be read.
#[allow(unsafe_code, reason = "C ABI export")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_share(arguments: *const BnCallbackValue, count: u32) -> *mut c_void {
    crate::ffi_boundary_abi::guarded(std::ptr::null_mut(), || {
        TaskShares::of(arguments, count).map_or(std::ptr::null_mut(), |shares| {
            Box::into_raw(Box::new(shares)).cast()
        })
    })
}

/// Registers the library object of argument `index` in this thread's ARC core,
/// the task's own: its id there, or `0` when the argument named no live object.
#[allow(unsafe_code, reason = "C ABI export reading the task's context")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_adopt(context: *const c_void, index: u32) -> u64 {
    crate::ffi_boundary_abi::guarded(0, || {
        let shares = context.cast::<TaskShares>();
        if shares.is_null() || !shares.is_aligned() {
            return 0;
        }
        // SAFETY: `context` came from `bn_rt_task_share` and lives until the task ends.
        let shares = unsafe { &*shares };
        shares.adopt(index).unwrap_or_default()
    })
}

/// Starts an isolated library task with the originating call site restored.
#[allow(unsafe_code, reason = "C ABI export reading the task's context")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_library_task_enter(context: *const c_void) {
    crate::ffi_boundary_abi::guarded((), || {
        crate::trap_abi::bn_rt_run_enter();
        let shares = context.cast::<TaskShares>();
        if shares.is_null() || !shares.is_aligned() {
            return;
        }
        // SAFETY: the trampoline received this context from bn_rt_task_share;
        // its owner drops it only after this task exits.
        let site = unsafe { (*shares).site };
        crate::trap_abi::bn_rt_library_call_site(site);
    });
}

/// Drops the context of a task that ended or never ran.
#[allow(unsafe_code, reason = "C ABI export reclaiming the task's context")]
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_task_share_drop(context: *mut c_void) {
    let shares = context.cast::<TaskShares>();
    if shares.is_null() || !shares.is_aligned() {
        return;
    }
    crate::ffi_boundary_abi::guarded((), || {
        // SAFETY: `context` came from `bn_rt_task_share`, and its one owner drops it once.
        drop(unsafe { Box::from_raw(shares) });
    });
}

#[cfg(test)]
#[path = "task_share_tests.rs"]
mod task_share_tests;

#[cfg(test)]
#[path = "task_abi_tests.rs"]
mod task_abi_tests;
