// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Recursion over trees built from source text (a long chain of binary
//! operators is as deep as it has terms) grows the stack on the heap instead
//! of overflowing it, as `rustc`'s `ensure_sufficient_stack` does with the
//! same crate. Nesting is bounded by the parser (`NESTING_TOO_DEEP`); the
//! length of a chain only by the size of the source.

/// Below this much remaining stack a guarded call runs on a new segment.
const RED_ZONE: usize = 100 * 1024;
/// The size of each new stack segment.
const SEGMENT: usize = 1024 * 1024;

/// Runs `walk` with at least [`RED_ZONE`] bytes of stack available.
#[inline]
pub(crate) fn guarded<R>(walk: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(RED_ZONE, SEGMENT, walk)
}
