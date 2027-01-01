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

pub use bn_copy_abi::guarded;

/// Runs the body of an entry that has no failure answer: one its caller would
/// take for a fact, such as the length of a text. When `body` panics the
/// program ends with a diagnostic.
pub fn guarded_or_end<T>(body: impl FnOnce() -> T + UnwindSafe) -> T {
    catch_unwind(body).unwrap_or_else(|_| end_broken_runtime())
}

/// Runs the body of an entry whose caller reads a status and takes the
/// recorded `Error`: when `body` panics, records one and answers `status`.
pub fn guarded_or_report<T>(status: T, body: impl FnOnce() -> T + UnwindSafe) -> T {
    catch_unwind(body).unwrap_or_else(|_| {
        guarded((), || {
            crate::set_error(bn_catalog::text("memory", "runtime.panicked"));
        });
        status
    })
}

#[cold]
fn end_broken_runtime() -> ! {
    guarded((), || {
        crate::trap_abi::record_failure(crate::RuntimeFailure {
            code: crate::arc_abi::INVALID_IR_CODE,
            facts: vec![(
                "detail",
                bn_catalog::text("memory", "runtime.panicked").to_owned(),
            )],
        });
    });
    crate::arc_abi::abort_recorded_failure()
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
