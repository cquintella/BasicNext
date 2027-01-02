// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The module copy of a task or a library callback (`0.7.md`, "Isolation and
//! conformance"): its own ARC core and tables, from its first instruction
//! until what it still holds is gone.

use std::collections::{BTreeSet, HashMap};

use super::{CORE, free_object, new_core, try_with_core};
use crate::arc::ArcCore;

/// Drop guard that tears down a task's fresh ARC core and restores the outer
/// core on every exit path, including unwinds.
struct FreshCoreGuard {
    outer: Option<ArcCore>,
    outer_statics: Option<HashMap<u64, u64>>,
    outer_visits: Option<BTreeSet<u64>>,
    outer_boxes: Option<BTreeSet<usize>>,
}

impl FreshCoreGuard {
    fn enter() -> Self {
        let (outer, outer_statics, outer_visits, outer_boxes) = CORE.with(|thread| {
            (
                thread.core.replace(new_core()),
                thread.static_refs.replace(HashMap::new()),
                thread.accounted_visits.replace(BTreeSet::new()),
                thread.live_boxes.replace(BTreeSet::new()),
            )
        });
        Self {
            outer: Some(outer),
            outer_statics: Some(outer_statics),
            outer_visits: Some(outer_visits),
            outer_boxes: Some(outer_boxes),
        }
    }
}

impl Drop for FreshCoreGuard {
    fn drop(&mut self) {
        // Run library destructors while the task's own core is still installed
        // so any reentrant ARC calls inside a destructor target the task core,
        // never the outer core.
        loop {
            let drained =
                try_with_core(ArcCore::drain_live_library_objects_with_boxes).unwrap_or_default();
            if drained.is_empty() {
                break;
            }
            crate::trap_abi::taking_down(|| {
                for (destructor, address, box_address) in drained {
                    crate::ffi_boundary_abi::completes(|| {
                        bn_abi::run_library_destructor(destructor, address);
                    });
                    if box_address != 0 {
                        free_object(box_address);
                    }
                }
            });
        }
        let outer = self.outer.take();
        let outer_statics = self.outer_statics.take();
        let outer_visits = self.outer_visits.take();
        let outer_boxes = self.outer_boxes.take();
        let finished = CORE
            .try_with(|thread| {
                if let Some(statics) = outer_statics
                    && let Ok(mut slot) = thread.static_refs.try_borrow_mut()
                {
                    *slot = statics;
                }
                if let Some(visits) = outer_visits
                    && let Ok(mut slot) = thread.accounted_visits.try_borrow_mut()
                {
                    *slot = visits;
                }
                let finished_boxes = outer_boxes
                    .and_then(|boxes| {
                        thread
                            .live_boxes
                            .try_borrow_mut()
                            .ok()
                            .map(|mut slot| std::mem::replace(&mut *slot, boxes))
                    })
                    .unwrap_or_default();
                let finished_core = outer.and_then(|outer_core| {
                    thread
                        .core
                        .try_borrow_mut()
                        .ok()
                        .map(|mut slot| std::mem::replace(&mut *slot, outer_core))
                });
                (finished_core, finished_boxes)
            })
            .ok();
        if let Some((finished_core, finished_boxes)) = finished {
            if let Some(finished_core) = finished_core {
                for address in finished_core.live_addresses() {
                    free_object(address);
                }
            }
            for address in finished_boxes {
                if let Ok(address) = u64::try_from(address) {
                    free_object(address);
                }
            }
        }
    }
}

/// Runs `task`, an `ASYNC` task's trampoline call, on a fresh core: its
/// module copy's objects. When it returns (or unwinds), the end of the task is
/// the end of that program (`0.7.md`, "Isolation and conformance"): what the
/// copy still holds — through its `STATIC` fields or a cycle — ceases to exist
/// with no `DESTRUCTOR`, and its memory is freed, as `bni` drops the copy's
/// core. The worker's own core comes back afterwards.
pub fn run_in_fresh_core<R>(task: impl FnOnce() -> R) -> R {
    let _guard = FreshCoreGuard::enter();
    task()
}

/// A module copy under way on this thread. Dropped, its objects end, then its
/// tables, and the copy it replaced is current again.
pub(crate) struct ModuleCopy {
    _core: FreshCoreGuard,
    _tables: bn_copy_abi::FreshCopy,
}

impl ModuleCopy {
    pub(crate) fn enter() -> Self {
        let tables = bn_copy_abi::FreshCopy::enter();
        Self {
            _core: FreshCoreGuard::enter(),
            _tables: tables,
        }
    }
}

/// Adds an owner to every object this thread's copy still holds, so that the
/// release of what they hold destroys none, and returns their addresses. The
/// copy is over: its trace says no more.
pub(crate) fn hold_live_objects() -> Vec<u64> {
    try_with_core(|core| {
        core.set_trace(false);
        core.hold_live_objects()
    })
    .unwrap_or_default()
}
