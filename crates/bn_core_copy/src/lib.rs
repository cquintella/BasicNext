// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The resources of one module copy (`0.6.md`, "Isolation and conformance"):
//! the program's, and a fresh one for each `ASYNC` task and `BNWeb` handler
//! both backends run. Every handle table — files, sockets, loggers, SQLite
//! connections, JSON documents, … — belongs to the copy that runs on the
//! current thread, created empty on first use ([`table`]). A copy shares no
//! handle with another, so no table is shared between threads.
//!
//! The end of a task is the end of its copy's program: [`run`] drops the
//! copy's tables when the task returns, and each resource ends as its type's
//! `Drop` ends it — a file or socket closes, a connection closes (its open
//! transaction rolls back), a document is freed. The tables live here,
//! unified across static libraries via C ABI exports.

#![allow(
    unsafe_code,
    clippy::allow_attributes_without_reason,
    reason = "DEC-55: FFI runtime table unification"
)]

use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

#[derive(Debug)]
pub struct TableEntry {
    pub ptr: *mut c_void,
    pub clone: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub drop: unsafe extern "C" fn(*mut c_void),
}

impl Drop for TableEntry {
    fn drop(&mut self) {
        // SAFETY: Invokes the type-erased drop function supplied by the registering crate.
        unsafe { (self.drop)(self.ptr) };
    }
}

pub type CopyTables = HashMap<(u64, u64), TableEntry>;

thread_local! {
    static COPY_TABLES: RefCell<CopyTables> = RefCell::new(HashMap::new());
}

/// Enters a fresh copy context.
///
/// # Safety
///
/// Must be paired with a subsequent call to [`bn_core_copy_leave`] on the same thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_core_copy_enter() -> *mut c_void {
    let old = COPY_TABLES.take();
    Box::into_raw(Box::new(old)).cast()
}

/// Leaves the copy context, restoring previous copy tables.
///
/// # Safety
///
/// `previous` must be a pointer returned by a preceding call to [`bn_core_copy_enter`] on the same thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_core_copy_leave(previous: *mut c_void) {
    let old = if previous.is_null() {
        HashMap::new()
    } else {
        // SAFETY: previous was returned by a preceding bn_core_copy_enter on the same thread.
        unsafe { *Box::from_raw(previous.cast::<CopyTables>()) }
    };
    let finished = COPY_TABLES.replace(old);
    drop(finished);
}

/// Retrieves or instantiates a thread-local copy table entry.
///
/// # Safety
///
/// The function pointers `create`, `clone`, and `drop` must be valid and conform to the
/// memory layout of the table associated with the given type ID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_core_copy_table(
    type_id_low: u64,
    type_id_high: u64,
    create: unsafe extern "C" fn() -> *mut c_void,
    clone: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    drop: unsafe extern "C" fn(*mut c_void),
) -> *mut c_void {
    let key = (type_id_low, type_id_high);
    COPY_TABLES.with_borrow_mut(|tables| {
        if let Some(entry) = tables.get(&key) {
            // SAFETY: Invokes the type-erased clone function for the existing entry.
            return unsafe { (entry.clone)(entry.ptr) };
        }
        // SAFETY: Invokes create to allocate a default instance of the table.
        let raw = unsafe { create() };
        // SAFETY: Invokes clone on the newly created instance.
        let cloned = unsafe { clone(raw) };
        tables.insert(
            key,
            TableEntry {
                ptr: raw,
                clone,
                drop,
            },
        );
        cloned
    })
}

unsafe extern "C" fn create_table<T: Default + Send + Sync + 'static>() -> *mut c_void {
    let arc = Arc::new(T::default());
    Arc::into_raw(arc).cast_mut().cast()
}

unsafe extern "C" fn clone_table<T: Send + Sync + 'static>(ptr: *mut c_void) -> *mut c_void {
    // SAFETY: ptr was created by create_table<T> or a previous clone_table<T>.
    let arc = std::mem::ManuallyDrop::new(unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) });
    let cloned = Arc::clone(&arc);
    Arc::into_raw(cloned).cast_mut().cast()
}

unsafe extern "C" fn drop_table<T: Send + Sync + 'static>(ptr: *mut c_void) {
    // SAFETY: ptr was created by create_table<T> and is being dropped by TableEntry.
    let arc = unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) };
    drop(arc);
}

/// The table of type `T` of the copy that runs on this thread, created empty
/// on first use. Each table is its own type, so two never share an entry.
#[must_use]
pub fn table<T: Default + Send + Sync + 'static>() -> Arc<T> {
    let mut hasher1 = DefaultHasher::new();
    TypeId::of::<T>().hash(&mut hasher1);
    let low = hasher1.finish();

    let mut hasher2 = DefaultHasher::new();
    std::any::type_name::<T>().hash(&mut hasher2);
    let high = hasher2.finish();

    // SAFETY: bn_core_copy_table calls create_table, clone_table, drop_table with matching types T.
    let ptr = unsafe {
        bn_core_copy_table(
            low,
            high,
            create_table::<T>,
            clone_table::<T>,
            drop_table::<T>,
        )
    };
    // SAFETY: ptr was created by clone_table<T> which yields an Arc<T> with an incremented refcount.
    unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) }
}

/// Runs `task` as the program of a fresh copy: it starts with no table, and
/// when it returns — or unwinds — its tables are dropped and the thread's
/// own copy comes back.
pub fn run<R>(task: impl FnOnce() -> R) -> R {
    let _copy = FreshCopy {
        // SAFETY: bn_core_copy_enter captures outer copy tables and resets thread state.
        outer: unsafe { bn_core_copy_enter() },
    };
    task()
}

/// Puts the outer copy back when the task's copy ends.
struct FreshCopy {
    outer: *mut c_void,
}

impl Drop for FreshCopy {
    fn drop(&mut self) {
        // SAFETY: bn_core_copy_leave restores outer copy tables and drops the task tables.
        unsafe { bn_core_copy_leave(self.outer) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Counter(Mutex<u32>);

    static DROPPED: AtomicUsize = AtomicUsize::new(0);

    #[derive(Default)]
    struct Resource;

    impl Drop for Resource {
        fn drop(&mut self) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn a_task_copy_starts_empty_and_its_tables_end_with_it() {
        *table::<Counter>().0.lock().unwrap() = 7;
        let inner = run(|| {
            let fresh = *table::<Counter>().0.lock().unwrap();
            let _resource = table::<Resource>();
            *table::<Counter>().0.lock().unwrap() = 9;
            fresh
        });
        assert_eq!(inner, 0, "the task's copy starts with no table");
        assert_eq!(
            *table::<Counter>().0.lock().unwrap(),
            7,
            "the outer copy is back"
        );
        assert_eq!(
            DROPPED.load(Ordering::Relaxed),
            1,
            "the task's resource ended"
        );
    }

    #[test]
    fn each_thread_runs_its_own_copy() {
        *table::<Counter>().0.lock().unwrap() = 3;
        let other = std::thread::spawn(|| *table::<Counter>().0.lock().unwrap())
            .join()
            .unwrap();
        assert_eq!(other, 0);
    }
}
