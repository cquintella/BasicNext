// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One library object held by several module copies. An id means something
//! only in the core that gave it, so a task cannot use the id its caller
//! holds: the caller's core gives a [`LibraryShare`], which travels with the
//! task, and the task's core registers the same payload under an id of its
//! own. The payload ends once, with the last core or share that holds it, on
//! whichever thread that is (`0.7.md`, "Isolation and conformance").

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{ArcCore, ArcError, LibraryDestructor, ObjectId, Site, SlotKind};

/// How many cores and shares hold one library payload. A clone is the same
/// count and not one more holder: a REPL turn copies a whole core to be able
/// to undo the turn, and the two copies are one holder.
#[derive(Clone, Debug)]
pub(super) struct Holders(Arc<AtomicU64>);

impl Holders {
    /// The count of a payload its first core holds.
    pub(super) fn first() -> Self {
        Self(Arc::new(AtomicU64::new(1)))
    }

    /// The same count, with one more holder.
    fn join(&self) -> Self {
        self.0.fetch_add(1, Ordering::Relaxed);
        self.clone()
    }

    /// One holder fewer; `true` for the last, which ends the payload after
    /// everything the other holders did to it.
    pub(super) fn leave(&self) -> bool {
        self.0.fetch_sub(1, Ordering::AcqRel) == 1
    }
}

/// One holder of a library object outside any core, such as a task that has
/// not started. Its drop gives the object up.
#[derive(Debug)]
pub struct LibraryShare {
    class: Cow<'static, str>,
    payload: u64,
    destructor: Option<LibraryDestructor>,
    holders: Holders,
}

impl Drop for LibraryShare {
    fn drop(&mut self) {
        if self.holders.leave() {
            let (destructor, payload) = (self.destructor, self.payload);
            crate::ffi_boundary_abi::completes(|| {
                bn_abi::run_library_destructor(destructor, payload);
            });
        }
    }
}

impl ArcCore {
    /// One more holder of the live library object `id`, or `None` when `id`
    /// is not one.
    #[must_use]
    pub fn share_library(&self, id: ObjectId) -> Option<LibraryShare> {
        if !self.owns_generation(id.generation()) {
            return None;
        }
        let slot = self.slots.get(id.index())?;
        if slot.generation != id.generation() || slot.strong == 0 {
            return None;
        }
        let SlotKind::Library {
            destructor,
            holders,
            ..
        } = &slot.kind
        else {
            return None;
        };
        Some(LibraryShare {
            class: slot.class.clone(),
            payload: slot.address,
            destructor: *destructor,
            holders: holders.join(),
        })
    }

    /// Registers the object of `share` in this core, which becomes one more
    /// holder of it.
    ///
    /// # Errors
    ///
    /// [`ArcError::SlotsExhausted`] when no slot can be allocated.
    pub fn adopt_library(&mut self, share: &LibraryShare, at: Site) -> Result<ObjectId, ArcError> {
        let holders = share.holders.join();
        let kind = SlotKind::Library {
            destructor: share.destructor,
            holders: holders.clone(),
            box_address: 0,
            box_class: None,
        };
        let adopted = self.try_register_slot(share.class.clone(), share.payload, kind, at);
        if adopted.is_err() {
            // Never the last: `share` still holds the object.
            holders.leave();
        }
        adopted
    }
}

#[cfg(test)]
#[path = "library_share_tests.rs"]
mod tests;
