// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The stack BN calls may use on a thread, and `STACK_OVERFLOW` when a call
//! would pass it.

use bn_diag::Diagnostic;
use bn_source::Span;

/// Stack the interpreter lets BN calls use on a thread whose size nobody
/// told it: a thread Rust spawns has 2 MiB, so 1 MiB leaves the rest for
/// the frames of one more call and the error report.
pub(crate) const DEFAULT_STACK_BUDGET: usize = 1024 * 1024;

/// Spawns the thread `name`, where BN calls may use `program.stack_bytes`
/// (0.7.md, "Program stack"), then runs `run` on it: every host of the
/// interpreter (`bni`, `bnr`, `bni dap`) reaches the same recursion depth.
///
/// # Errors
///
/// The system's error when the thread cannot be created.
pub fn spawn_program_thread<F, T>(name: &str, run: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    bn_rt::spawn_program_thread(name.to_owned(), run)
}

pub(crate) fn stack_budget() -> usize {
    bn_rt::program_stack().unwrap_or(DEFAULT_STACK_BUDGET)
}

/// An address on the current stack: how deep the thread's stack is, by the
/// distance to an address taken earlier on the same thread.
#[inline(never)]
pub(crate) fn stack_address() -> usize {
    let marker = 0_u8;
    std::ptr::addr_of!(marker) as usize
}

/// `STACK_OVERFLOW` for the call to `name` at `span` (0.7.md, "Recursion
/// depth"): the program stops instead of the interpreter aborting.
#[must_use]
pub(crate) fn stack_overflow(name: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::STACK_OVERFLOW,
        vec![("name".into(), name.into().into())],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    // The schema (one `name`) and the primary label are fixed here.
    .unwrap_or_else(|reason| unreachable!("{reason}"))
}
