// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A count that threads change without sharing one word of memory.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const STRIPES: usize = 16;

/// One word on its own cache lines: 128 bytes covers the pairs of lines that
/// x86-64 fetches together and the lines of Apple processors.
#[repr(align(128))]
struct Stripe(AtomicU64);

/// Each thread adds to one stripe. A text may end on another thread than it
/// began, so one stripe may wrap below 0; their wrapping sum is the count.
pub(super) struct StripedCount([Stripe; STRIPES]);

thread_local! {
    static STRIPE: Cell<Option<usize>> = const { Cell::new(None) };
}

fn stripe() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    STRIPE
        .try_with(|own| {
            own.get().unwrap_or_else(|| {
                let taken = NEXT.fetch_add(1, Ordering::Relaxed) % STRIPES;
                own.set(Some(taken));
                taken
            })
        })
        .unwrap_or_default()
}

impl StripedCount {
    pub(super) const fn new() -> Self {
        Self([const { Stripe(AtomicU64::new(0)) }; STRIPES])
    }

    pub(super) fn add(&self) {
        self.0[stripe()].0.fetch_add(1, Ordering::Release);
    }

    pub(super) fn remove(&self) {
        self.0[stripe()].0.fetch_sub(1, Ordering::Release);
    }

    pub(super) fn total(&self) -> u64 {
        self.0.iter().fold(0, |sum, stripe| {
            sum.wrapping_add(stripe.0.load(Ordering::Acquire))
        })
    }
}

#[cfg(test)]
#[path = "live_count_tests.rs"]
mod tests;
