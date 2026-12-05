// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The workers behind `HOST.Net.Resolve` and `HOST.Net.Reverse`.
//! `getaddrinfo` cannot be interrupted, so a timeout is a logical
//! cancellation: the caller stops waiting, a lookup that has not started is
//! never started, and one that has started finishes and is dropped.
//!
//! The number of threads is fixed ([`LOOKUP_WORKERS`]), the number of lookups
//! in flight (queued or running) has a ceiling ([`LOOKUPS_IN_FLIGHT_MAX`]),
//! and a lookup past the ceiling fails at once with [`Refusal`]. No thread is
//! created per lookup, and no lock is held while waiting for one.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// Threads that run name lookups, for the whole process.
pub const LOOKUP_WORKERS: usize = 4;
/// Lookups queued or running at once; a further one is refused.
pub const LOOKUPS_IN_FLIGHT_MAX: usize = 32;

/// Why a lookup was not answered, other than by running out of time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The in-flight ceiling is reached: the lookup was not queued.
    Full { in_flight_max: usize },
    /// The lookup started and then died (it panicked) without an answer.
    Lost,
    /// The lookup threads could not start (the operating system refused).
    Unavailable,
}

/// A place in the pool, given back when the lookup that holds it ends, also
/// by a panic.
struct Place(Arc<Shared>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

const QUEUED: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;

type Job = Box<dyn FnOnce() + Send>;

struct Shared {
    queue: Mutex<VecDeque<Job>>,
    wake: Condvar,
    in_flight: AtomicUsize,
    in_flight_max: usize,
}

/// A fixed set of worker threads and a bounded queue.
pub struct LookupPool {
    shared: Arc<Shared>,
}

impl LookupPool {
    /// Starts `workers` threads. They live as long as the process.
    ///
    /// # Errors
    ///
    /// The operating system's error when a thread cannot start; threads
    /// already started stay idle on an empty queue.
    pub fn new(workers: usize, in_flight_max: usize) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            in_flight: AtomicUsize::new(0),
            in_flight_max,
        });
        for index in 0..workers {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name(format!("bn-lookup-{index}"))
                .spawn(move || work(&shared))?;
        }
        Ok(Self { shared })
    }

    /// The pool every `HOST.Net` lookup of the process shares, started at the
    /// first lookup. A start that fails is not kept: the next lookup tries again.
    ///
    /// # Errors
    ///
    /// [`Refusal::Unavailable`] when the lookup threads cannot start.
    pub fn global() -> Result<&'static Self, Refusal> {
        static POOL: OnceLock<LookupPool> = OnceLock::new();
        static STARTING: Mutex<()> = Mutex::new(());
        if let Some(pool) = POOL.get() {
            return Ok(pool);
        }
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pool) = POOL.get() {
            return Ok(pool);
        }
        let pool =
            Self::new(LOOKUP_WORKERS, LOOKUPS_IN_FLIGHT_MAX).map_err(|_| Refusal::Unavailable)?;
        Ok(POOL.get_or_init(|| pool))
    }

    /// Runs `lookup` on a worker and waits at most `timeout` for its answer;
    /// `Ok(None)` is the timeout.
    ///
    /// # Errors
    ///
    /// [`Refusal::Full`] when the in-flight ceiling is reached, [`Refusal::Lost`]
    /// when the lookup died after it started.
    pub fn run<T, F>(&self, timeout: Duration, lookup: F) -> Result<Option<T>, Refusal>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let shared = &self.shared;
        // Reserve a place first; the check and the increment are one step.
        let reserved =
            shared
                .in_flight
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                    (count < shared.in_flight_max).then_some(count + 1)
                });
        if reserved.is_err() {
            return Err(Refusal::Full {
                in_flight_max: shared.in_flight_max,
            });
        }
        let state = Arc::new(AtomicU8::new(QUEUED));
        let (sender, receiver) = mpsc::sync_channel(1);
        let job_state = Arc::clone(&state);
        let job_shared = Arc::clone(shared);
        let job: Job = Box::new(move || {
            // The place is held from the queue until a worker takes the job,
            // so the queue never outgrows the ceiling; it is given back here,
            // whether the lookup runs, was cancelled, or panics.
            let _place = Place(job_shared);
            if job_state
                .compare_exchange(QUEUED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                // The caller gave up before a worker took it: never started.
                return;
            }
            let _ = sender.send(lookup());
        });
        shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(job);
        shared.wake.notify_one();
        match receiver.recv_timeout(timeout) {
            Ok(answer) => Ok(Some(answer)),
            Err(RecvTimeoutError::Timeout) => {
                // Not started: cancel it, so the worker that takes it drops it
                // unrun. Either way the worker gives the place back.
                let _ =
                    state.compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
                Ok(None)
            }
            Err(RecvTimeoutError::Disconnected) => {
                if state.load(Ordering::Acquire) == RUNNING {
                    Err(Refusal::Lost)
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Lookups queued or running now.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.shared.in_flight.load(Ordering::Acquire)
    }
}

impl std::fmt::Debug for LookupPool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LookupPool")
            .field("in_flight", &self.in_flight())
            .finish_non_exhaustive()
    }
}

fn work(shared: &Shared) -> ! {
    loop {
        let job = {
            let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(job) = queue.pop_front() {
                    break job;
                }
                queue = shared
                    .wake
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        // A panic in a lookup must not take the worker, or its place, away.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
}

#[cfg(test)]
#[path = "lookup_pool_tests.rs"]
mod tests;
