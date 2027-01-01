// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Process-wide tracking tables for native `STRING` capacities, debug heap
//! liveness, and tagged error records.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_char;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

static TRACKED_CAPACITIES: AtomicUsize = AtomicUsize::new(0);

/// Capacity table for uniquely owned heap strings grown by `bn_rt_str_concat`.
/// Tracks `(payload_address -> payload_capacity_bytes)` without changing the
/// 16-byte `[ref_count u64][len u64]` header ABI.
fn string_capacities() -> &'static Mutex<HashMap<usize, usize>> {
    static CAPACITIES: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    CAPACITIES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn record_string_capacity(ptr: *const c_char, capacity: usize) {
    let inserted = string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ptr.expose_provenance(), capacity)
        .is_none();
    if inserted {
        TRACKED_CAPACITIES.fetch_add(1, Ordering::Release);
    }
}

pub(super) fn take_string_capacity(ptr: *const c_char) -> Option<usize> {
    if TRACKED_CAPACITIES.load(Ordering::Acquire) == 0 {
        return None;
    }
    let removed = string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance());
    if removed.is_some() {
        TRACKED_CAPACITIES.fetch_sub(1, Ordering::Release);
    }
    removed
}

pub(super) fn clear_string_capacity(ptr: *const c_char) {
    if TRACKED_CAPACITIES.load(Ordering::Acquire) == 0 {
        return;
    }
    if string_capacities()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ptr.expose_provenance())
        .is_some()
    {
        TRACKED_CAPACITIES.fetch_sub(1, Ordering::Release);
    }
}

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
    guard.freed.remove(&addr);
    guard.live.insert(addr);
    drop(guard);
    TOTAL_ERROR_RECORDS_CREATED.fetch_add(1, Ordering::Release);
    LIVE_ERROR_RECORDS.fetch_add(1, Ordering::Release);
}

pub(super) fn clear_freed_error_record(ptr: *const c_char) {
    if !error_records_exist() {
        return;
    }
    let addr = ptr.expose_provenance();
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .remove(&addr);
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
                }
            } else {
                guard.freed.clear();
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
    if !error_records_exist() {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .live
        .contains(&ptr.expose_provenance())
}

pub(super) fn was_freed_error_record(ptr: *const c_char) -> bool {
    if !error_records_exist() {
        return false;
    }
    error_record_registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .freed
        .contains_key(&ptr.expose_provenance())
}
