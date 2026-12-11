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
