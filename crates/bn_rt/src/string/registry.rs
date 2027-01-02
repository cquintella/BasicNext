// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Process-wide tracking tables for debug heap liveness of native `STRING`s
//! and tagged error records.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_char;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

#[cfg(debug_assertions)]
fn live_heap_strings() -> &'static Mutex<HashSet<usize>> {
    static REGISTRY: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(debug_assertions)]
pub(super) fn register_heap_string(ptr: *const c_char) {
    let addr = ptr.expose_provenance();
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(addr);
}

#[cfg(debug_assertions)]
pub(super) fn unregister_heap_string(ptr: *const c_char) -> bool {
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance())
}

#[cfg(debug_assertions)]
pub(super) fn is_registered_heap_string(ptr: *const c_char) -> bool {
    live_heap_strings()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&ptr.expose_provenance())
}

const MAX_FREED_ERROR_RECORDS: usize = 65_536;

/// How many record addresses, live or freed, fall in each slot. A STRING whose
/// slot is 0 is no record, which spares its release the lock of the registry.
/// A count goes up under that lock and may go down just after it: for a moment it
/// can be too high, which costs one lock, and never too low.
static RECORD_SLOTS: [AtomicU32; RECORD_SLOT_COUNT] =
    [const { AtomicU32::new(0) }; RECORD_SLOT_COUNT];
const RECORD_SLOT_COUNT: usize = 65_536;
/// Heap blocks start at a multiple of this, so the lower bits say nothing.
const BLOCK_ALIGNMENT: usize = 16;

fn record_slot(addr: usize) -> &'static AtomicU32 {
    &RECORD_SLOTS[(addr / BLOCK_ALIGNMENT) % RECORD_SLOT_COUNT]
}

/// False only when `addr` is no record, live or freed. Whoever holds a pointer
/// to a record got it after its registration, so it sees the slot taken.
fn may_be_record(addr: usize) -> bool {
    record_slot(addr).load(Ordering::Acquire) != 0
}

struct ErrorRecordRegistry {
    live: HashSet<usize>,
    freed: HashMap<usize, u64>,
    freed_order: VecDeque<(usize, u64)>,
    freed_seq: u64,
}

fn error_record_registry() -> &'static Mutex<ErrorRecordRegistry> {
    static REGISTRY: OnceLock<Mutex<ErrorRecordRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(ErrorRecordRegistry {
            live: HashSet::new(),
            freed: HashMap::new(),
            freed_order: VecDeque::new(),
            freed_seq: 0,
        })
    })
}

/// Live `TaggedErrorRecord` allocations. Tests read it; not a HOST surface.
pub(super) static LIVE_ERROR_RECORDS: AtomicU64 = AtomicU64::new(0);
/// Count of `TaggedErrorRecord` allocations ever created in this process.
/// Allows the `STRING` release fast path to skip the error-record registry lock
/// when no error record has been created.
static TOTAL_ERROR_RECORDS_CREATED: AtomicU64 = AtomicU64::new(0);

/// How many heap `TaggedErrorRecord`s have not been freed yet.
#[must_use]
pub fn live_error_record_count() -> u64 {
    LIVE_ERROR_RECORDS.load(Ordering::Acquire)
}

pub(crate) fn register_error_record(ptr: *const c_char) {
    let addr = ptr.expose_provenance();
    let mut guard = error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let was_freed = guard.freed.remove(&addr).is_some();
    if guard.live.insert(addr) && !was_freed {
        record_slot(addr).fetch_add(1, Ordering::Release);
    }
    drop(guard);
    TOTAL_ERROR_RECORDS_CREATED.fetch_add(1, Ordering::Release);
    LIVE_ERROR_RECORDS.fetch_add(1, Ordering::Release);
}

pub(super) fn clear_freed_error_record(ptr: *const c_char) {
    let addr = ptr.expose_provenance();
    if !may_be_record(addr) {
        return;
    }
    let cleared = error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .remove(&addr);
    if cleared.is_some() {
        record_slot(addr).fetch_sub(1, Ordering::Release);
    }
}

pub(super) fn unregister_error_record(ptr: *const c_char) -> bool {
    let addr = ptr.expose_provenance();
    let mut guard = error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let removed = guard.live.remove(&addr);
    if removed {
        while guard.freed.len() >= MAX_FREED_ERROR_RECORDS
            || guard.freed_order.len() >= MAX_FREED_ERROR_RECORDS
        {
            if let Some((oldest_addr, oldest_seq)) = guard.freed_order.pop_front() {
                if guard.freed.get(&oldest_addr) == Some(&oldest_seq) {
                    guard.freed.remove(&oldest_addr);
                    record_slot(oldest_addr).fetch_sub(1, Ordering::Release);
                }
            } else {
                // Every freed record has its entry in the order, so none is left.
                break;
            }
        }
        guard.freed_seq = guard.freed_seq.wrapping_add(1);
        let seq = guard.freed_seq;
        guard.freed.insert(addr, seq);
        guard.freed_order.push_back((addr, seq));
    }
    removed
}

/// Whether this process ever made an error record: before that no address is one.
pub(super) fn error_records_exist() -> bool {
    TOTAL_ERROR_RECORDS_CREATED.load(Ordering::Acquire) != 0
}

pub(super) fn is_registered_error_record(ptr: *const c_char) -> bool {
    if !may_be_record(ptr.expose_provenance()) {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .live
        .contains(&ptr.expose_provenance())
}

pub(super) fn was_freed_error_record(ptr: *const c_char) -> bool {
    if !may_be_record(ptr.expose_provenance()) {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .contains_key(&ptr.expose_provenance())
}
