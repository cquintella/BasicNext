// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What an ending signal, an interrupt and the end of the program do while a
//! child is being started.

use std::sync::atomic::{AtomicU64, Ordering};

/// Open spawn windows and what ending signals left for them, in one
/// atomic word so a handler and a window never both miss a signal:
/// - the low word counts open windows;
/// - [`PENDING_KILL`]: a signal arrived while a window was open, so a
///   closing window ends the live groups (its child is named by then);
/// - the bits at [`SIGNAL_SHIFT`]: an ending signal the last window to
///   close raises again;
/// - [`TERMINATING`]: an ending signal is acting now.
///
/// No window opens once a signal is recorded or acting, or while a kill
/// is pending: the count drains and no child starts that the handler
/// could no longer reach.
pub(crate) struct SpawnGate {
    state: AtomicU64,
}

const OPEN_MASK: u64 = u32::MAX as u64;
const PENDING_KILL: u64 = 1 << u32::BITS;
const SIGNAL_SHIFT: u32 = u32::BITS + 1;
/// Signal numbers fit in eight bits on every Unix Basic Next targets.
const SIGNAL_MASK: u64 = 0xFF << SIGNAL_SHIFT;
const TERMINATING: u64 = 1 << (SIGNAL_SHIFT + 8);

/// What an ending signal does in its handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Verdict {
    /// A child is being started: the windows act on the signal.
    Held,
    /// End the live groups and raise the signal again now.
    EndNow,
}

/// What a closing window must do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Deferred {
    pub(crate) kill_groups: bool,
    pub(crate) signal: Option<libc::c_int>,
}

impl SpawnGate {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU64::new(0),
        }
    }

    /// Opens a window; `false` once an ending signal is recorded or
    /// acting, or while an interrupt is ending the open windows (or the
    /// count is full); no child may start then.
    pub(crate) fn open(&self) -> bool {
        self.state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                let refused = state & (TERMINATING | SIGNAL_MASK | PENDING_KILL) != 0
                    || state & OPEN_MASK == OPEN_MASK;
                (!refused).then_some(state + 1)
            })
            .is_ok()
    }

    /// From the handler of an ending signal. Held only when a window is
    /// open and no ending signal is recorded yet: a second one acts at
    /// once, so a start that never returns cannot hold it back. Atomics
    /// only.
    pub(crate) fn on_ending_signal(&self, signal: libc::c_int) -> Verdict {
        let recorded = u64::try_from(signal)
            .ok()
            .filter(|number| (1..=SIGNAL_MASK >> SIGNAL_SHIFT).contains(number))
            .map_or(0, |number| number << SIGNAL_SHIFT);
        let mut verdict = Verdict::EndNow;
        let _ = self
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                let hold = recorded != 0
                    && state & OPEN_MASK != 0
                    && state & (SIGNAL_MASK | TERMINATING) == 0;
                verdict = if hold { Verdict::Held } else { Verdict::EndNow };
                Some(if hold {
                    state | PENDING_KILL | recorded
                } else {
                    state | TERMINATING
                })
            });
        verdict
    }

    /// From the interrupt handler of a session: asks the open windows to
    /// end the live groups. Atomics only.
    pub(crate) fn on_interrupt(&self) {
        let _ = self
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                // Always a write, even with no window open: the next `open`
                // reads it, and so sees the session flag set before it.
                Some(if state & OPEN_MASK == 0 {
                    state
                } else {
                    state | PENDING_KILL
                })
            });
    }

    /// The program is ending by itself: no window opens from now on, and an
    /// open one ends its child when it closes.
    pub(crate) fn shut(&self) {
        self.state
            .fetch_or(TERMINATING | PENDING_KILL, Ordering::AcqRel);
    }

    /// Whether a child is being started.
    pub(crate) fn has_open(&self) -> bool {
        self.state.load(Ordering::Acquire) & OPEN_MASK != 0
    }

    /// Closes one window. Every close ends the live groups while a kill
    /// is pending; the last one clears what was recorded and takes the
    /// signal to raise, leaving the gate terminating so no window opens
    /// before the raise ends the program.
    pub(crate) fn close(&self) -> Deferred {
        let previous = self
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                Some(match state & OPEN_MASK {
                    0 => state,
                    // A signal to raise keeps the gate shut until the
                    // raise ends the program.
                    1 if state & SIGNAL_MASK != 0 => TERMINATING,
                    1 => state & TERMINATING,
                    _ => state - 1,
                })
            })
            .unwrap_or(0);
        let last = previous & OPEN_MASK == 1;
        let number = (previous & SIGNAL_MASK) >> SIGNAL_SHIFT;
        Deferred {
            kill_groups: previous & OPEN_MASK != 0 && previous & PENDING_KILL != 0,
            signal: libc::c_int::try_from(number)
                .ok()
                .filter(|signal| last && *signal != 0),
        }
    }
}
