// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The resources of one module copy (`0.7.md`, "Isolation and conformance"):
//! the program's, and a fresh one for each `ASYNC` task and library callback
//! both backends run. Every handle table — files, sockets, and library
//! handles — belongs to the copy that runs on the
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
    reason = "FFI runtime table unification"
)]

use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{UnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Runs `body`, returning `failure` when it panics: a panic that reaches an
/// `extern "C"` frame aborts the process. The default panic hook has already
/// written the panic message to stderr.
pub fn guarded<T>(failure: T, body: impl FnOnce() -> T + UnwindSafe) -> T {
    catch_unwind(body).unwrap_or(failure)
}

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
    /// The id of the copy that runs on this thread; 0 until one asks for it.
    static COPY_ID: Cell<u64> = const { Cell::new(0) };
}

/// The next copy id. An id names one copy for the life of the process.
static NEXT_COPY_ID: AtomicU64 = AtomicU64::new(1);

/// What [`bn_copy_abi_enter`] puts away: the outer copy.
struct OuterCopy {
    tables: CopyTables,
    id: u64,
}

/// The id of the module copy that runs on this thread: never 0, and never
/// used again after the copy ends.
#[unsafe(no_mangle)]
pub extern "C" fn bn_copy_abi_id() -> u64 {
    guarded(0, || {
        if COPY_ID.get() == 0 {
            COPY_ID.set(NEXT_COPY_ID.fetch_add(1, Ordering::Relaxed));
        }
        COPY_ID.get()
    })
}

/// An action for the end of a copy, with the word its library gave.
pub type EndAction = extern "C" fn(u64);

/// The actions of one copy. They are a table of the copy, so they run when its
/// tables end, whichever way the copy ends.
#[derive(Debug, Default)]
struct EndActions(Mutex<Vec<(EndAction, u64)>>);

impl Drop for EndActions {
    fn drop(&mut self) {
        let actions = std::mem::take(self.0.get_mut().unwrap_or_else(PoisonError::into_inner));
        for (action, data) in actions.into_iter().rev() {
            action(data);
        }
    }
}

/// Runs `action(data)` when the copy that runs on this thread ends, the last
/// registered first.
pub fn at_end(action: EndAction, data: u64) {
    let actions = table::<EndActions>();
    let mut actions = actions.0.lock().unwrap_or_else(PoisonError::into_inner);
    actions.push((action, data));
}

/// Enters a fresh copy context.
///
/// # Safety
///
/// Must be paired with a subsequent call to [`bn_copy_abi_leave`] on the same thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_copy_abi_enter() -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        let outer = OuterCopy {
            tables: COPY_TABLES.take(),
            id: COPY_ID.replace(0),
        };
        Box::into_raw(Box::new(outer)).cast()
    })
}

/// Leaves the copy context, restoring previous copy tables.
///
/// # Safety
///
/// `previous` must be a pointer returned by a preceding call to [`bn_copy_abi_enter`] on the same thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_copy_abi_leave(previous: *mut c_void) {
    guarded((), || {
        let outer = if previous.is_null() {
            OuterCopy {
                tables: HashMap::new(),
                id: 0,
            }
        } else {
            // SAFETY: previous was returned by a preceding bn_copy_abi_enter on the same thread.
            unsafe { *Box::from_raw(previous.cast::<OuterCopy>()) }
        };
        let finished = COPY_TABLES.replace(outer.tables);
        COPY_ID.set(outer.id);
        drop(finished);
    });
}

/// Retrieves or instantiates a thread-local copy table entry.
///
/// # Safety
///
/// The function pointers `create`, `clone`, and `drop` must be valid and conform to the
/// memory layout of the table associated with the given type ID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bn_copy_abi_table(
    type_id_low: u64,
    type_id_high: u64,
    create: unsafe extern "C" fn() -> *mut c_void,
    clone: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    drop: unsafe extern "C" fn(*mut c_void),
) -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        let key = (type_id_low, type_id_high);
        COPY_TABLES.with_borrow_mut(|tables| {
            if let Some(entry) = tables.get(&key) {
                // SAFETY: Invokes the type-erased clone function for the existing entry.
                return unsafe { (entry.clone)(entry.ptr) };
            }
            // SAFETY: Invokes create to allocate a default instance of the table.
            let raw = unsafe { create() };
            if raw.is_null() {
                return raw;
            }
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
    })
}

unsafe extern "C" fn create_table<T: Default + Send + Sync + 'static>() -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        let arc = Arc::new(T::default());
        Arc::into_raw(arc).cast_mut().cast()
    })
}

unsafe extern "C" fn clone_table<T: Send + Sync + 'static>(ptr: *mut c_void) -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        // SAFETY: ptr was created by create_table<T> or a previous clone_table<T>.
        let arc =
            std::mem::ManuallyDrop::new(unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) });
        let cloned = Arc::clone(&arc);
        Arc::into_raw(cloned).cast_mut().cast()
    })
}

unsafe extern "C" fn drop_table<T: Send + Sync + 'static>(ptr: *mut c_void) {
    guarded((), || {
        // SAFETY: ptr was created by create_table<T> and is being dropped by TableEntry.
        let arc = unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) };
        drop(arc);
    });
}

/// The table of type `T` of the copy that runs on this thread, created empty
/// on first use. Each table is its own type, so two never share an entry.
///
/// # Panics
///
/// When the table cannot be made: its `Default` panicked.
#[must_use]
pub fn table<T: Default + Send + Sync + 'static>() -> Arc<T> {
    let mut hasher1 = DefaultHasher::new();
    TypeId::of::<T>().hash(&mut hasher1);
    let low = hasher1.finish();

    let mut hasher2 = DefaultHasher::new();
    std::any::type_name::<T>().hash(&mut hasher2);
    let high = hasher2.finish();

    // SAFETY: bn_copy_abi_table calls create_table, clone_table, drop_table with matching types T.
    let ptr = unsafe {
        bn_copy_abi_table(
            low,
            high,
            create_table::<T>,
            clone_table::<T>,
            drop_table::<T>,
        )
    };
    assert!(!ptr.is_null(), "bn_copy_abi_table");
    // SAFETY: ptr was created by clone_table<T> which yields an Arc<T> with an incremented refcount.
    unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) }
}

/// Runs `task` as the program of a fresh copy: it starts with no table, and
/// when it returns — or unwinds — its tables are dropped and the thread's
/// own copy comes back.
pub fn run<R>(task: impl FnOnce() -> R) -> R {
    let _copy = FreshCopy::enter();
    task()
}

/// A fresh module copy on this thread, from `enter` until it is dropped: what
/// its tables hold ends then, and the outer copy is current again.
#[derive(Debug)]
pub struct FreshCopy {
    outer: *mut c_void,
}

impl FreshCopy {
    /// # Panics
    ///
    /// When this thread has no copy to put away.
    #[must_use]
    pub fn enter() -> Self {
        // SAFETY: paired with `bn_copy_abi_leave` in `drop`; the pointer
        // field keeps the guard on this thread.
        let outer = unsafe { bn_copy_abi_enter() };
        // Without it the task would run in the outer copy, and the end of the
        // task would take the outer copy's tables.
        assert!(!outer.is_null(), "bn_copy_abi_enter");
        Self { outer }
    }
}

impl Drop for FreshCopy {
    fn drop(&mut self) {
        // SAFETY: bn_copy_abi_leave restores outer copy tables and drops the task tables.
        unsafe { bn_copy_abi_leave(self.outer) };
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
