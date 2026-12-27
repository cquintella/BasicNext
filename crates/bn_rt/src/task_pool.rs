// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Bounded queue and worker threads for isolated core tasks.

use super::{STATUS_SATURATED, STATUS_TASK_FAILED};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

const CORE_TASK_WORKERS: usize = 8;
const CORE_TASK_MAX_PENDING: usize = 256;

type Job = Box<dyn FnOnce() + Send + 'static>;

pub(super) struct CoreTaskPool {
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    /// Workers that started; a pool with none refuses every task.
    workers: usize,
}

impl CoreTaskPool {
    fn new() -> Self {
        Self::with_workers(CORE_TASK_WORKERS)
    }

    pub(super) fn with_workers(count: usize) -> Self {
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

    pub(super) fn try_submit(&self, job: Job) -> Result<(), i32> {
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

pub(super) fn core_pool() -> &'static CoreTaskPool {
    static POOL: OnceLock<CoreTaskPool> = OnceLock::new();
    POOL.get_or_init(CoreTaskPool::new)
}
