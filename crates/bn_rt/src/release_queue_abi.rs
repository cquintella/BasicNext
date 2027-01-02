// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The releases of a compiled program that wait while objects are destroyed.
//!
//! An object whose last reference is gone releases its fields, and a field may
//! hold the last reference to another object. The emitted field release of a
//! class defers each of its releases here, and the release that started the
//! destruction does them in one loop, so a chain of any length takes the stack
//! of one object. The queue is a stack per thread: what the newest object
//! held comes before what was already waiting, the order of 0.7.md ("Zero
//! strong → destructor").
//!
//! The emitted code calls, for one object: `open`, the field release (which
//! calls `defer` for each reference), `close`, and, in the release that started
//! the destruction, `drain`.

use std::cell::RefCell;
use std::ffi::{c_char, c_void};

use crate::ffi_boundary_abi::guarded;

/// What releases one value: emitted code, which never unwinds.
pub(crate) type Step = extern "C" fn(payload: *mut c_void, line: u32, column: u32);

/// What `close` returns when nothing waits.
const NONE_WAITS: i64 = -1;

/// Entries the queue keeps room for between two destructions: what a large
/// vector or a wide object took beyond it goes back to the system.
const KEPT_ENTRIES: usize = 1024;

#[derive(Clone, Copy)]
struct Waiting {
    step: Step,
    payload: *mut c_void,
    line: u32,
    column: u32,
    /// The library call site in force when the release was deferred.
    library_call_site: *const c_char,
}

thread_local! {
    static WAITING: RefCell<Vec<Waiting>> = const { RefCell::new(Vec::new()) };
}

/// Runs `action` on the queue of this thread, or `None` when the thread is
/// past the end of its storage.
fn with_queue<T>(action: impl FnOnce(&mut Vec<Waiting>) -> T) -> Option<T> {
    WAITING
        .try_with(|queue| {
            queue
                .try_borrow_mut()
                .ok()
                .map(|mut queue| action(&mut queue))
        })
        .ok()
        .flatten()
}

/// Where the entries of the object about to release its fields will start.
pub(crate) fn open() -> u64 {
    guarded(0, || {
        with_queue(|queue| queue.len())
            .and_then(|length| u64::try_from(length).ok())
            .unwrap_or(0)
    })
}

/// `step(payload, line, column)` waits for `drain`. A null
/// payload holds no reference and is skipped. Without memory for the entry the
/// program ends with `ALLOCATION_TOO_LARGE`.
pub(crate) fn defer(step: Option<Step>, payload: *mut c_void, line: u32, column: u32) {
    let Some(step) = step else {
        return;
    };
    if payload.is_null() {
        return;
    }
    let stored = guarded(false, || {
        let entry = Waiting {
            step,
            payload,
            line,
            column,
            library_call_site: crate::trap_abi::current_library_call_site(),
        };
        with_queue(|queue| {
            let room = queue.try_reserve(1).is_ok();
            if room {
                queue.push(entry);
            }
            room
        })
        .unwrap_or(false)
    });
    if !stored {
        crate::arc_abi::abort_allocation_failed(size_of::<Waiting>() as u64);
    }
}

/// The entries from `from` on are those of one object: the first one deferred
/// is the next one released. Returns `from`, or `-1` when it deferred nothing.
pub(crate) fn close(from: u64) -> i64 {
    guarded(NONE_WAITS, || {
        let (Ok(start), Ok(result)) = (usize::try_from(from), i64::try_from(from)) else {
            return NONE_WAITS;
        };
        with_queue(|queue| match queue.get_mut(start..) {
            Some(entries) if !entries.is_empty() => {
                entries.reverse();
                result
            }
            _ => NONE_WAITS,
        })
        .unwrap_or(NONE_WAITS)
    })
}

/// Releases what waits from `from` on, and what those releases defer. No
/// borrow of the queue is alive while a step runs: a `DESTRUCTOR` releases
/// objects too, above `from`.
pub(crate) fn drain(from: i64) {
    let Ok(from) = usize::try_from(from) else {
        return;
    };
    while let Some(entry) = guarded(None, || next_above(from)) {
        let previous = crate::trap_abi::bn_rt_library_call_site(entry.library_call_site);
        (entry.step)(entry.payload, entry.line, entry.column);
        crate::trap_abi::bn_rt_library_call_site(previous);
    }
}

fn next_above(from: usize) -> Option<Waiting> {
    with_queue(|queue| {
        if queue.len() > from {
            return queue.pop();
        }
        if queue.is_empty() && queue.capacity() > KEPT_ENTRIES {
            *queue = Vec::new();
        }
        None
    })
    .flatten()
}

#[cfg(test)]
#[path = "release_queue_abi_tests.rs"]
mod tests;
