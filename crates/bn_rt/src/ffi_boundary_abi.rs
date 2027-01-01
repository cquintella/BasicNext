// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The panic boundary of an `extern "C"` entry.
//!
//! A Rust panic that reaches an `extern "C"` frame aborts the process. Every
//! entry a native library or a runtime thread calls runs its body here: a
//! panic becomes the entry's failure value and the process keeps running.
//! The default panic hook has already written the panic message to stderr.

use std::panic::{UnwindSafe, catch_unwind};

/// Runs `body`, returning `failure` when it panics.
pub fn guarded<T>(failure: T, body: impl FnOnce() -> T + UnwindSafe) -> T {
    catch_unwind(body).unwrap_or(failure)
}

/// Runs `step` and tells whether it returned instead of panicking.
pub fn completes(step: impl FnOnce() + UnwindSafe) -> bool {
    guarded(false, || {
        step();
        true
    })
}

/// Runs `step` (a library destructor), then `end` whatever came of it: an
/// object whose destruction started is always ended. Gives the value of `end`,
/// or `None` when `step` panicked.
pub fn end_after<T>(step: impl FnOnce() + UnwindSafe, end: impl FnOnce() -> T) -> Option<T> {
    let completed = completes(step);
    let ended = end();
    completed.then_some(ended)
}

#[cfg(test)]
#[path = "ffi_boundary_abi_tests.rs"]
mod tests;
