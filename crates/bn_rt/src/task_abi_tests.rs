// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every accepted core task moves from Pending through Running to exactly one
//! terminal state, Completed or Failed, and that state wakes every waiter,
//! whether the task succeeded, reported an error, unwound, or never ran.

use std::sync::{Arc, Barrier};
use std::time::Duration;

use bn_abi::callback::{BnCallbackError, BnCallbackValue};

use super::{CoreTaskPool, TaskCell, TaskPublisher, TaskState, new_task_cell};

/// How long a waiter may take to see a state the test already published.
const WAIT: Duration = Duration::from_secs(10);

fn state_of(cell: &TaskCell) -> TaskState {
    cell.0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .state
}

/// Waits for a terminal state from `waiters` threads at once; returns the
/// state each one saw, or `None` for a waiter that timed out.
fn wait_from_threads(
    cell: &TaskCell,
    waiters: usize,
) -> Vec<std::thread::JoinHandle<Option<TaskState>>> {
    let ready = Arc::new(Barrier::new(waiters + 1));
    let handles = (0..waiters)
        .map(|_| {
            let cell = Arc::clone(cell);
            let ready = Arc::clone(&ready);
            std::thread::spawn(move || {
                ready.wait();
                super::wait_terminal(&cell, WAIT)
            })
        })
        .collect();
    ready.wait();
    handles
}

fn error_with(code: u32) -> BnCallbackError {
    let mut error = BnCallbackError::empty();
    error.code = code;
    error
}

#[test]
fn task_state_1_success_moves_pending_running_completed_and_wakes_all() {
    let cell = new_task_cell();
    assert_eq!(state_of(&cell), TaskState::Pending);
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let waiters = wait_from_threads(&cell, 3);
    publisher.start();
    assert_eq!(state_of(&cell), TaskState::Running);
    publisher.publish(BnCallbackValue::null(), BnCallbackError::empty());
    for waiter in waiters {
        assert_eq!(waiter.join().expect("waiter"), Some(TaskState::Completed));
    }
}

#[test]
fn task_state_1_callback_error_is_failed() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    publisher.publish(BnCallbackValue::null(), error_with(5));
    assert_eq!(state_of(&cell), TaskState::Failed);
    let code = cell
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .error
        .0
        .code;
    assert_eq!(code, 5, "the task's own error is kept");
}

#[test]
fn task_state_1_an_unwinding_task_publishes_failed() {
    let cell = new_task_cell();
    let waiters = wait_from_threads(&cell, 2);
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        publisher.start();
        panic!("simulated worker unwind");
    }));
    assert!(unwound.is_err());
    for waiter in waiters {
        assert_eq!(waiter.join().expect("waiter"), Some(TaskState::Failed));
    }
}

#[test]
fn task_state_1_a_task_that_never_runs_publishes_failed() {
    let cell = new_task_cell();
    let waiters = wait_from_threads(&cell, 2);
    drop(TaskPublisher::new(Arc::clone(&cell)));
    for waiter in waiters {
        assert_eq!(waiter.join().expect("waiter"), Some(TaskState::Failed));
    }
}

#[test]
fn task_state_1_a_terminal_state_is_published_once() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    publisher.publish(BnCallbackValue::null(), BnCallbackError::empty());
    // The publisher is consumed; its drop must not overwrite Completed.
    assert_eq!(state_of(&cell), TaskState::Completed);
}

#[test]
fn task_state_1_a_pool_without_workers_refuses_and_fails_the_task() {
    let pool = CoreTaskPool::with_workers(0);
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let refused = pool.try_submit(Box::new(move || {
        publisher.start();
        publisher.publish(BnCallbackValue::null(), BnCallbackError::empty());
    }));
    assert!(refused.is_err(), "no worker would ever run the task");
    assert_eq!(
        super::wait_terminal(&cell, WAIT),
        Some(TaskState::Failed),
        "the refused task does not leave a waiter hanging"
    );
}

/// Runs the test `name` alone in a child process (live-string counts are
/// process-wide); returns `true` in the child, where the test body runs.
fn in_child(name: &str) -> bool {
    const CHILD: &str = "BN_TASK_OWNER_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let output = crate::string::reexec::run_exact_child(name, CHILD);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the child ran no test named {name}"
    );
    false
}

fn bn_string(text: &[u8]) -> *mut std::ffi::c_char {
    crate::string::bn_rt_str_from_bytes(text.as_ptr(), text.len())
}

fn string_value(ptr: *mut std::ffi::c_char) -> BnCallbackValue {
    let mut value = BnCallbackValue::null();
    value.kind = bn_abi::callback::BnCallbackValueKind::String;
    value.payload.bytes.data = ptr.cast::<u8>().cast_const();
    value
}

#[test]
fn task_owner_1_a_string_result_outlives_repeated_awaits_and_is_released_once() {
    if !in_child(
        "task_abi::task_abi_tests::task_owner_1_a_string_result_outlives_repeated_awaits_and_is_released_once",
    ) {
        return;
    }
    let before = crate::string::live_string_count();
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    publisher.publish(string_value(bn_string(b"done")), BnCallbackError::empty());
    for _ in 0..3 {
        // Each AWAIT hands the caller its own reference, which it releases.
        let result = cell
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .result
            .0;
        super::retain_await_result(result);
        let text = super::result_string(&result);
        assert_eq!(crate::string::bn_rt_str_release(text), 0);
    }
    assert_eq!(
        crate::string::live_string_count(),
        before + 1,
        "the task keeps one"
    );
    drop(cell);
    assert_eq!(crate::string::live_string_count(), before, "released once");
}

#[test]
fn task_owner_1_an_unwinding_task_releases_what_it_wrote() {
    if !in_child("task_abi::task_abi_tests::task_owner_1_an_unwinding_task_releases_what_it_wrote")
    {
        return;
    }
    let before = crate::string::live_string_count();
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut slots = super::TaskSlots::new();
        publisher.start();
        slots.result = string_value(bn_string(b"partial"));
        slots.error.message = bn_string(b"half an error");
        panic!("simulated unwind after the task wrote its slots");
    }));
    assert!(unwound.is_err());
    assert_eq!(super::wait_terminal(&cell, WAIT), Some(TaskState::Failed));
    drop(cell);
    assert_eq!(crate::string::live_string_count(), before);
}

#[test]
fn task_owner_1_an_error_message_is_released_once() {
    if !in_child("task_abi::task_abi_tests::task_owner_1_an_error_message_is_released_once") {
        return;
    }
    let before = crate::string::live_string_count();
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let mut error = error_with(5);
    error.message = bn_string(b"task failed");
    publisher.publish(BnCallbackValue::null(), error);
    assert_eq!(state_of(&cell), TaskState::Failed);
    drop(cell);
    assert_eq!(crate::string::live_string_count(), before);
}

#[test]
fn task_owner_1_a_refused_task_releases_its_arguments() {
    if !in_child("task_abi::task_abi_tests::task_owner_1_a_refused_task_releases_its_arguments") {
        return;
    }
    let before = crate::string::live_string_count();
    let argument = bn_string(b"argument");
    let arguments = vec![super::SendValue(string_value(argument))];
    super::retain_string_args(&arguments);
    let guard = super::ArgsGuard(arguments);
    let pool = CoreTaskPool::with_workers(0);
    assert!(pool.try_submit(Box::new(move || drop(guard))).is_err());
    // The caller's own reference is all that is left.
    assert_eq!(crate::string::live_string_count(), before + 1);
    assert_eq!(crate::string::bn_rt_str_release(argument), 0);
    assert_eq!(crate::string::live_string_count(), before);
}

/// A task result outside the task scalars breaks the contract: the task
/// fails, and nothing is released on whatever thread drops it.
#[test]
fn task_owner_1_a_handle_result_fails_the_task() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    let mut handle = BnCallbackValue::null();
    handle.kind = bn_abi::callback::BnCallbackValueKind::Handle;
    handle.payload.handle = 41;
    publisher.publish(handle, BnCallbackError::empty());
    let outcome = cell
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(outcome.state, TaskState::Failed);
    assert_eq!(
        outcome.result.0.kind,
        bn_abi::callback::BnCallbackValueKind::Null
    );
}

fn integer_value(number: i64) -> BnCallbackValue {
    let mut value = BnCallbackValue::null();
    value.kind = bn_abi::callback::BnCallbackValueKind::Integer;
    value.payload.integer = number;
    value
}

/// The state and, for an integer result, its value, as a waiter sees them.
fn seen(cell: &TaskCell) -> (TaskState, Option<i64>, u32) {
    let outcome = cell
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let number = (outcome.result.0.kind == bn_abi::callback::BnCallbackValueKind::Integer)
        .then(|| result_integer(&outcome.result.0));
    (outcome.state, number, outcome.error.0.code)
}

#[test]
fn task_wait_1_completion_before_waiting_is_seen_by_every_await() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    publisher.publish(integer_value(42), BnCallbackError::empty());
    for _ in 0..5 {
        assert_eq!(
            super::wait_terminal(&cell, Duration::from_millis(1)),
            Some(TaskState::Completed)
        );
        assert_eq!(seen(&cell), (TaskState::Completed, Some(42), 0));
    }
}

#[test]
fn task_wait_1_completion_during_waiting_gives_every_waiter_one_value() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    let ready = Arc::new(Barrier::new(5));
    let waiters: Vec<_> = (0..4)
        .map(|_| {
            let cell = Arc::clone(&cell);
            let ready = Arc::clone(&ready);
            std::thread::spawn(move || {
                ready.wait();
                let state = super::wait_terminal(&cell, WAIT);
                (state, seen(&cell))
            })
        })
        .collect();
    ready.wait();
    publisher.publish(integer_value(7), BnCallbackError::empty());
    for waiter in waiters {
        let (state, view) = waiter.join().expect("waiter");
        assert_eq!(state, Some(TaskState::Completed));
        assert_eq!(view, (TaskState::Completed, Some(7), 0));
    }
}

#[test]
fn task_wait_1_a_timed_out_wait_leaves_the_task_to_finish() {
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    assert_eq!(super::wait_terminal(&cell, Duration::from_millis(1)), None);
    assert_eq!(
        seen(&cell).0,
        TaskState::Pending,
        "a timeout changes nothing"
    );
    publisher.start();
    assert_eq!(super::wait_terminal(&cell, Duration::from_millis(1)), None);
    publisher.publish(BnCallbackValue::null(), error_with(5));
    for _ in 0..3 {
        assert_eq!(
            super::wait_terminal(&cell, Duration::from_millis(1)),
            Some(TaskState::Failed)
        );
        assert_eq!(
            seen(&cell),
            (TaskState::Failed, None, 5),
            "one stable error"
        );
    }
}

#[test]
fn task_wait_1_releasing_a_running_task_releases_its_result_once() {
    if !in_child(
        "task_abi::task_abi_tests::task_wait_1_releasing_a_running_task_releases_its_result_once",
    ) {
        return;
    }
    let before = crate::string::live_string_count();
    let cell = new_task_cell();
    let publisher = TaskPublisher::new(Arc::clone(&cell));
    publisher.start();
    // The caller releases its Task while the task still runs.
    drop(cell);
    publisher.publish(string_value(bn_string(b"late")), BnCallbackError::empty());
    assert_eq!(crate::string::live_string_count(), before);
}

/// A task through the C ABI: it writes the integer 42.
#[allow(unsafe_code, reason = "a C ABI task callback writes its result slot")]
extern "C" fn answer(
    _context: *mut std::ffi::c_void,
    _arguments: *const BnCallbackValue,
    _count: u32,
    result: *mut BnCallbackValue,
    _error: *mut BnCallbackError,
) -> u32 {
    // SAFETY: the core passes its live, aligned result slot.
    unsafe { *result = integer_value(42) };
    0
}

#[test]
fn task_wait_1_repeated_await_through_the_abi_returns_one_value() {
    let mut task = 0_u64;
    let submitted = super::bn_rt_core_async_submit(
        std::ptr::null(),
        Some(answer),
        std::ptr::null_mut(),
        None,
        std::ptr::null(),
        0,
        &raw mut task,
    );
    assert_eq!(submitted, 0);
    for _ in 0..3 {
        let mut result = BnCallbackValue::null();
        let mut error = BnCallbackError::empty();
        let status = super::bn_rt_core_async_await(
            std::ptr::null(),
            task,
            10_000,
            &raw mut result,
            &raw mut error,
        );
        assert_eq!(status, 0);
        assert_eq!(result.kind, bn_abi::callback::BnCallbackValueKind::Integer);
        assert_eq!(result_integer(&result), 42);
    }
    assert_eq!(crate::arc_abi::bn_rt_arc_release(task, 0, 0), 0);
}

#[allow(unsafe_code, reason = "reads the integer member of a callback value")]
fn result_integer(value: &BnCallbackValue) -> i64 {
    assert_eq!(value.kind, bn_abi::callback::BnCallbackValueKind::Integer);
    // SAFETY: an Integer value carries its payload in `integer`.
    unsafe { value.payload.integer }
}

/// Held shut until the test opens it, so the gated task is still running
/// when the first `AWAIT` times out.
static GATE: (std::sync::Mutex<bool>, std::sync::Condvar) =
    (std::sync::Mutex::new(false), std::sync::Condvar::new());

/// A task through the C ABI that waits for [`GATE`], then writes 42.
#[allow(unsafe_code, reason = "a C ABI task callback writes its result slot")]
extern "C" fn gated_answer(
    _context: *mut std::ffi::c_void,
    _arguments: *const BnCallbackValue,
    _count: u32,
    result: *mut BnCallbackValue,
    _error: *mut BnCallbackError,
) -> u32 {
    let (lock, opened) = &GATE;
    let mut open = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while !*open {
        open = opened
            .wait(open)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    drop(open);
    // SAFETY: the core passes its live, aligned result slot.
    unsafe { *result = integer_value(42) };
    0
}

#[test]
fn task_wait_1_an_await_that_times_out_leaves_the_running_task_to_finish() {
    let mut task = 0_u64;
    let submitted = super::bn_rt_core_async_submit(
        std::ptr::null(),
        Some(gated_answer),
        std::ptr::null_mut(),
        None,
        std::ptr::null(),
        0,
        &raw mut task,
    );
    assert_eq!(submitted, 0);
    let mut result = integer_value(99);
    let mut error = error_with(5);
    let first =
        super::bn_rt_core_async_await(std::ptr::null(), task, 1, &raw mut result, &raw mut error);
    assert_eq!(first, super::STATUS_TIMEOUT, "the task is still gated");
    assert_eq!(result.kind, bn_abi::callback::BnCallbackValueKind::Null);
    assert_eq!(error.code, 0);
    assert!(
        error.message.is_null(),
        "timeout clears the callback error slot"
    );
    {
        let (lock, opened) = &GATE;
        *lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        opened.notify_all();
    }
    for _ in 0..3 {
        let status = super::bn_rt_core_async_await(
            std::ptr::null(),
            task,
            10_000,
            &raw mut result,
            &raw mut error,
        );
        assert_eq!(status, 0);
        assert_eq!(result_integer(&result), 42);
    }
    assert_eq!(crate::arc_abi::bn_rt_arc_release(task, 0, 0), 0);
}

/// A task through the C ABI that writes a string result and then fails.
#[allow(unsafe_code, reason = "a C ABI task callback writes its result slot")]
extern "C" fn string_then_fail(
    _context: *mut std::ffi::c_void,
    _arguments: *const BnCallbackValue,
    _count: u32,
    result: *mut BnCallbackValue,
    error: *mut BnCallbackError,
) -> u32 {
    // SAFETY: the core passes its live, aligned result and error slots.
    unsafe {
        *result = string_value(bn_string(b"half done"));
    }
    // SAFETY: as above.
    unsafe {
        (*error).code = 5;
    }
    1
}

/// On failure AWAIT hands the caller no result to own: `out_result` is
/// null, so a caller that releases it cannot release the task's string.
#[test]
fn task_owner_1_a_failed_await_hands_out_no_result() {
    let mut task = 0_u64;
    let submitted = super::bn_rt_core_async_submit(
        std::ptr::null(),
        Some(string_then_fail),
        std::ptr::null_mut(),
        None,
        std::ptr::null(),
        0,
        &raw mut task,
    );
    assert_eq!(submitted, 0);
    for _ in 0..2 {
        let mut result = integer_value(99);
        let mut error = BnCallbackError::empty();
        let status = super::bn_rt_core_async_await(
            std::ptr::null(),
            task,
            10_000,
            &raw mut result,
            &raw mut error,
        );
        assert_ne!(status, 0, "the task failed");
        assert_eq!(result.kind, bn_abi::callback::BnCallbackValueKind::Null);
    }
    assert_eq!(crate::arc_abi::bn_rt_arc_release(task, 0, 0), 0);
}
