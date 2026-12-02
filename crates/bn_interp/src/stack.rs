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

thread_local! {
    static STACK_BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(DEFAULT_STACK_BUDGET) };
}

/// Sets the stack BN calls may use on this thread: a driver that runs the
/// program on a thread of known size gives its size less a margin.
fn set_stack_budget(bytes: usize) {
    STACK_BUDGET.with(|budget| budget.set(bytes));
}

/// Stack of a thread that runs BN code. The tree-walking interpreter
/// recurses once per BN call; a platform's default thread stack (1 MiB on
/// Windows, 2 MiB for a spawned Rust thread) would make the reachable
/// recursion depth depend on the host and on who started the thread.
const PROGRAM_STACK: usize = 64 * 1024 * 1024;

/// The part of [`PROGRAM_STACK`] BN calls do not use: the frames of one more
/// call and the `STACK_OVERFLOW` report.
const PROGRAM_STACK_MARGIN: usize = 8 * 1024 * 1024;

/// Spawns the thread `name` with [`PROGRAM_STACK`] and the matching budget,
/// then runs `run` on it: every host of the interpreter (`bni`, `bnr`,
/// `bni dap`) reaches the same recursion depth.
///
/// # Errors
///
/// The system's error when the thread cannot be created.
pub fn spawn_program_thread<F, T>(name: &str, run: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_owned())
        .stack_size(PROGRAM_STACK)
        .spawn(move || {
            set_stack_budget(PROGRAM_STACK - PROGRAM_STACK_MARGIN);
            run()
        })
}

pub(crate) fn stack_budget() -> usize {
    STACK_BUDGET.with(std::cell::Cell::get)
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
