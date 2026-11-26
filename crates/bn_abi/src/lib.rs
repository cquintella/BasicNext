// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The C ABI a Basic Next library links against.
//!
//! A library receives a [`bn_ctx`] for the call and nothing else. The host
//! owns the context and the [`bn_report`] it points at. Text recorded with
//! [`bn_report_set`] is copied; the library's pointers are not kept.

pub mod callback;
mod machine;
mod report;
mod text;
pub mod thunk;

pub use machine::machine_host;

pub use report::{
    bn_report_clear, bn_report_set, has_machine_regions, report_failure, report_stop,
};
pub use text::{HOST_TRANSFER_MAX_BYTES, bounded_bytes, bounded_text, transfer_slice};

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::os::raw::c_char;

thread_local! {
    static LAST_HOST_IO_ERROR: RefCell<Option<io::Error>> = const { RefCell::new(None) };
}

/// Records the `io::Error` a host callback encountered before returning a
/// non-zero status, so the calling library sink can inspect the exact error
/// without changing the v0 host table layout.
pub fn set_last_host_io_error(error: io::Error) {
    LAST_HOST_IO_ERROR.with(|slot| *slot.borrow_mut() = Some(error));
}

/// Takes the `io::Error` recorded by the most recent host callback on this
/// thread, if any.
#[must_use]
pub fn take_last_host_io_error() -> Option<io::Error> {
    LAST_HOST_IO_ERROR.with(|slot| slot.borrow_mut().take())
}

/// The ABI version this crate serves. Version 0 may still change.
pub const ABI_VERSION: u32 = 0;

/// `bn_report_set` wrote the report.
pub const BN_OK: i32 = 0;

/// The context or its report pointer was null.
pub const BN_NULL_ARGUMENT: i32 = 1;

/// A text argument had no terminator inside [`MAX_REPORT_TEXT_BYTES`].
pub const BN_TEXT_UNTERMINATED: i32 = 2;

/// The status a member with the `stop` result convention returns to stop the
/// program; the call's report names the run-time diagnostic in `message`.
pub const BN_STOP: i32 = 3;

/// The longest report text `bn_report_set` will copy, excluding the terminator.
pub const MAX_REPORT_TEXT_BYTES: usize = 4096;

/// `size` fields are `u32`. These records are a few words.
#[allow(
    clippy::cast_possible_truncation,
    reason = "bn_ctx and bn_host_v1 are a few words, far below u32::MAX"
)]
const fn record_size<T>() -> u32 {
    std::mem::size_of::<T>() as u32
}

/// Failure recorded for one call. The host owns the three strings.
#[allow(non_camel_case_types, reason = "the C ABI spells this bn_report")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct bn_report {
    pub code: i32,
    pub operation: *mut c_char,
    pub message: *mut c_char,
    pub cause: *mut c_char,
}

/// Answers whether the program declared `capability`.
pub type BnAllows = extern "C" fn(*mut c_void, *const c_char) -> i32;

/// Writes `length` bytes to the program's console.
pub type BnConsoleWrite = extern "C" fn(*mut c_void, *const u8, i64) -> i32;

/// Flushes the program's console.
pub type BnConsoleFlush = extern "C" fn(*mut c_void) -> i32;

/// Opens `path` for append and writes the file handle.
pub type BnFileOpenAppend = extern "C" fn(*mut c_void, *const c_char, *mut u64) -> i32;

/// Writes `length` bytes to `file`.
pub type BnFileWrite = extern "C" fn(*mut c_void, u64, *const u8, i64) -> i32;

/// Closes `file`.
pub type BnFileClose = extern "C" fn(*mut c_void, u64) -> i32;

/// Milliseconds since the Unix epoch.
pub type BnTimestampMs = extern "C" fn(*mut c_void) -> i64;

/// Calls a Basic Next function. The slot is part of version 0; this bucket
/// does not implement it.
pub type BnInvoke = extern "C" fn(*mut c_void, u64, *const u64, i64) -> i32;

/// Destructor for a library object registered in the core ARC.
pub type BnLibraryDestructor = extern "C" fn(*mut c_void);

/// Registers a library payload of `class` with its `destructor` in the ARC core.
pub type BnArcRegister =
    extern "C" fn(*mut c_void, *const c_char, *mut c_void, Option<BnLibraryDestructor>) -> u64;

/// Resolves a library handle of `class` to its payload pointer, or null.
pub type BnArcResolve = extern "C" fn(*mut c_void, u64, *const c_char) -> *mut c_void;

/// Retains a handle in the ARC core (`0` on success, `-1` on error).
pub type BnArcRetain = extern "C" fn(*mut c_void, u64) -> i32;

/// Releases a handle in the ARC core (`0` on success, `-1` on error).
pub type BnArcRelease = extern "C" fn(*mut c_void, u64) -> i32;

/// Host services for one ABI version. Later versions only append fields.
#[allow(non_camel_case_types, reason = "the C ABI spells this bn_host_v1")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct bn_host_v1 {
    pub abi_version: u32,
    pub size: u32,
    pub allows: BnAllows,
    pub console_write: BnConsoleWrite,
    pub console_flush: BnConsoleFlush,
    pub file_open_append: BnFileOpenAppend,
    pub file_write: BnFileWrite,
    pub file_close: BnFileClose,
    pub timestamp_ms: BnTimestampMs,
    pub invoke: BnInvoke,
    pub arc_register: BnArcRegister,
    pub arc_resolve: BnArcResolve,
    pub arc_retain: BnArcRetain,
    pub arc_release: BnArcRelease,
}

/// Borrowed for one library call. A library does not keep any pointer into it.
#[allow(non_camel_case_types, reason = "the C ABI spells this bn_ctx")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct bn_ctx {
    pub abi_version: u32,
    pub size: u32,
    pub host: *const bn_host_v1,
    pub host_context: *mut c_void,
    pub copy: *mut c_void,
    pub report: *mut bn_report,
}

impl bn_report {
    /// An empty report. The host passes its address in [`bn_ctx::report`].
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            code: BN_OK,
            operation: std::ptr::null_mut(),
            message: std::ptr::null_mut(),
            cause: std::ptr::null_mut(),
        }
    }
}

impl bn_host_v1 {
    /// A table at version 0. `size` is the size of this struct.
    #[allow(
        clippy::too_many_arguments,
        reason = "bn_host_v1 is the flat C table; each slot is one argument"
    )]
    #[must_use]
    pub const fn new(
        allows: BnAllows,
        console_write: BnConsoleWrite,
        console_flush: BnConsoleFlush,
        file_open_append: BnFileOpenAppend,
        file_write: BnFileWrite,
        file_close: BnFileClose,
        timestamp_ms: BnTimestampMs,
        invoke: BnInvoke,
        arc_register: BnArcRegister,
        arc_resolve: BnArcResolve,
        arc_retain: BnArcRetain,
        arc_release: BnArcRelease,
    ) -> Self {
        Self {
            abi_version: ABI_VERSION,
            size: record_size::<Self>(),
            allows,
            console_write,
            console_flush,
            file_open_append,
            file_write,
            file_close,
            timestamp_ms,
            invoke,
            arc_register,
            arc_resolve,
            arc_retain,
            arc_release,
        }
    }
}

impl bn_ctx {
    /// A context at version 0. `copy` is null until a host has a module copy.
    #[must_use]
    pub const fn new(
        host: *const bn_host_v1,
        host_context: *mut c_void,
        report: *mut bn_report,
    ) -> Self {
        Self {
            abi_version: ABI_VERSION,
            size: record_size::<Self>(),
            host,
            host_context,
            copy: std::ptr::null_mut(),
            report,
        }
    }
}

/// Reconstructs a library payload pointer from its registered 64-bit address.
#[must_use]
pub fn payload_ptr(address: u64) -> *mut c_void {
    std::ptr::with_exposed_provenance_mut(usize::try_from(address).unwrap_or(0))
}

/// Invokes `destructor`, if present, on the library payload registered at `address`.
pub fn run_library_destructor(destructor: Option<BnLibraryDestructor>, address: u64) {
    if let Some(destroy) = destructor {
        destroy(payload_ptr(address));
    }
}
