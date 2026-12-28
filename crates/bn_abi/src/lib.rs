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
mod layout;
mod report;
mod text;
pub mod thunk;

pub use layout::{
    ABI_LAYOUT_METRICS, AbiLayoutMetric, BN_LAYOUT_MISMATCH, MAX_LAYOUT_METRICS,
    first_layout_mismatch,
};

pub use report::{
    bn_abi_verify_layout, bn_report_set, has_machine_regions, report_failure, report_stop,
};
pub use text::{
    HOST_STRING_MAX_BYTES, HOST_TRANSFER_MAX_BYTES, bounded_bytes, bounded_non_empty_text,
    bounded_static_str, bounded_text, copy_terminated, report_prefix, string_slice, transfer_slice,
    transfer_slice_mut,
};

use std::ffi::c_void;
use std::io;
use std::os::raw::c_char;

/// Host callback refusal codes returned directly across `bn_host_v1` function
/// pointers so `staticlib` and interpreted boundaries preserve `io::ErrorKind`
/// without cross-archive thread-local state.
pub const HOST_ERR_NOT_FOUND: i32 = -1;
pub const HOST_ERR_PERMISSION_DENIED: i32 = -2;
pub const HOST_ERR_INVALID_INPUT: i32 = -3;
pub const HOST_ERR_ALREADY_EXISTS: i32 = -4;
pub const HOST_ERR_IS_A_DIRECTORY: i32 = -5;
pub const HOST_ERR_BROKEN_PIPE: i32 = -6;
pub const HOST_ERR_TIMED_OUT: i32 = -7;
pub const HOST_ERR_INTERRUPTED: i32 = -8;
pub const HOST_ERR_WRITE_ZERO: i32 = -9;
pub const HOST_ERR_OTHER: i32 = -10;

/// Maps an [`io::Error`] from a host callback to a portable non-`BN_OK` status.
#[must_use]
pub fn host_status_from_io_error(error: &io::Error) -> i32 {
    match error.kind() {
        io::ErrorKind::NotFound => HOST_ERR_NOT_FOUND,
        io::ErrorKind::PermissionDenied => HOST_ERR_PERMISSION_DENIED,
        io::ErrorKind::InvalidInput => HOST_ERR_INVALID_INPUT,
        io::ErrorKind::AlreadyExists => HOST_ERR_ALREADY_EXISTS,
        io::ErrorKind::IsADirectory => HOST_ERR_IS_A_DIRECTORY,
        io::ErrorKind::BrokenPipe => HOST_ERR_BROKEN_PIPE,
        io::ErrorKind::TimedOut => HOST_ERR_TIMED_OUT,
        io::ErrorKind::Interrupted => HOST_ERR_INTERRUPTED,
        io::ErrorKind::WriteZero => HOST_ERR_WRITE_ZERO,
        _ => HOST_ERR_OTHER,
    }
}

/// Reconstructs an [`io::Error`] from a non-`BN_OK` host callback status.
#[must_use]
pub fn io_error_from_host_status(status: i32, fallback: io::ErrorKind) -> io::Error {
    let kind = match status {
        HOST_ERR_NOT_FOUND => io::ErrorKind::NotFound,
        HOST_ERR_PERMISSION_DENIED => io::ErrorKind::PermissionDenied,
        HOST_ERR_INVALID_INPUT => io::ErrorKind::InvalidInput,
        HOST_ERR_ALREADY_EXISTS => io::ErrorKind::AlreadyExists,
        HOST_ERR_IS_A_DIRECTORY => io::ErrorKind::IsADirectory,
        HOST_ERR_BROKEN_PIPE => io::ErrorKind::BrokenPipe,
        HOST_ERR_TIMED_OUT => io::ErrorKind::TimedOut,
        HOST_ERR_INTERRUPTED => io::ErrorKind::Interrupted,
        HOST_ERR_WRITE_ZERO => io::ErrorKind::WriteZero,
        _ => fallback,
    };
    io::Error::from(kind)
}

/// Open mode constants for [`BnFileOpen`].
pub const BN_FILE_OPEN_READ: i32 = 0;
pub const BN_FILE_OPEN_WRITE: i32 = 1;
pub const BN_FILE_OPEN_APPEND: i32 = 2;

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

/// The `Error.Code` of a failed call whose report carries no positive code
/// (language/0.7/error.md).
pub const REPORT_FALLBACK_CODE: i32 = 1;

/// The `Error.Code` of a failed library call whose report carries `reported`:
/// the code when positive, else [`REPORT_FALLBACK_CODE`]. The status the
/// member returned is never the code. One rule for `bni` and `bnc`
/// (language/0.7/error.md).
#[must_use]
pub const fn error_code(reported: i32) -> i32 {
    if reported > 0 {
        reported
    } else {
        REPORT_FALLBACK_CODE
    }
}

/// The longest report text `bn_report_set` will copy, excluding the terminator.
pub const MAX_REPORT_TEXT_BYTES: usize = 4096;

/// Public C runtime and ABI symbols a static provider may import at the C boundary.
pub const SDK_PUBLIC_CORE_IMPORTS: &[&str] = &[
    "bn_abi_verify_layout",
    "bn_report_set",
    "bn_rt_cstr_copy",
    "bn_rt_file_read_all",
    "bn_rt_str_len",
    "bn_rt_str_live_count",
    "bn_rt_str_release",
];

/// `size` fields are `u32`. These records are a few words.
#[allow(
    clippy::cast_possible_truncation,
    reason = "bn_ctx and bn_host_v1 are a few words, far below u32::MAX"
)]
const fn record_size<T>() -> u32 {
    std::mem::size_of::<T>() as u32
}

/// Failure recorded for one call. The host copies the texts when the call
/// returns.
#[allow(non_camel_case_types, reason = "the C ABI spells this bn_report")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct bn_report {
    pub code: i32,
    pub operation: *mut c_char,
    pub message: *mut c_char,
    pub cause: *mut c_char,
    /// `Error.Domain` of a forwarded `Error`; null for a failure of the library
    /// itself, whose domain the host supplies.
    pub domain: *mut c_char,
}

/// Interface identity exported by a native provider as `bn_<lib>_library_info`.
#[allow(non_camel_case_types, reason = "the C ABI spells this bn_library_info")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct bn_library_info {
    pub abi_version: u32,
    pub interface_hash: [u8; 32],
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

/// Borrows the exact UTF-8 byte view of a BN `STRING` argument, including empty
/// strings and embedded U+0000 bytes, without mutating its header or refcount.
///
/// Consumer: native providers reading a borrowed `STRING` parameter.
/// Ownership/lifetime: `*out_bytes` borrows the argument's payload for the call.
/// Failure: returns [`HOST_ERR_INVALID_INPUT`] (clearing non-null outputs to
/// null/0) when any out-pointer or `text` is null, lacks a valid STRING header,
/// or is not valid UTF-8.
pub type BnStringBytes = extern "C" fn(*mut c_void, *const c_char, *mut *const u8, *mut u64) -> i32;

/// Allocates a host-owned BN `STRING` copying `length` UTF-8 bytes (embedded
/// U+0000 allowed, up to [`HOST_STRING_MAX_BYTES`]) and writes it to `*out`.
///
/// Consumer: native providers returning `STRING`, `STRING OR Error`, or
/// `STRING OR NA OR Error` results.
/// Ownership/lifetime: transfers one host-owned reference (count 1) to `*out`.
/// Returning it across the call transfers ownership to the host; on any error
/// path before return, the provider must release it via [`BnStringRelease`] and
/// leave `*out` null. Source bytes are copied during the call.
/// Failure: returns [`HOST_ERR_INVALID_INPUT`] (with `*out = null` and no
/// allocation) when `out` is null, `length` is negative or exceeds
/// [`HOST_STRING_MAX_BYTES`], `bytes` is null for `length > 0`, or `bytes` is
/// not valid UTF-8; returns [`HOST_ERR_OTHER`] on allocation failure.
pub type BnStringNew = extern "C" fn(*mut c_void, *const u8, i64, *mut *mut c_char) -> i32;

/// Releases one host-owned reference to a `STRING` returned by [`BnStringNew`].
///
/// Consumer: native providers cleaning up a `STRING` on an error path before
/// returning failure.
/// Ownership/lifetime: consumes one strong reference; null is a no-op returning
/// [`BN_OK`]. The pointer must not be used after its last reference drops.
pub type BnStringRelease = extern "C" fn(*mut c_void, *mut c_char) -> i32;

/// Opens `path` in `mode` ([`BN_FILE_OPEN_READ`], [`BN_FILE_OPEN_WRITE`], or
/// [`BN_FILE_OPEN_APPEND`]) under the live host filesystem policy and writes
/// the host-owned handle into `*out_file`.
///
/// Consumer: native providers performing policy-governed file I/O.
/// Ownership/lifetime: the host owns the underlying OS descriptor and hands out
/// a non-zero handle; the provider closes it via `file_close`.
/// Failure: sets `*out_file = 0` before validation/policy checks (no open
/// handle on refusal). Returns [`HOST_ERR_INVALID_INPUT`] on null/empty/invalid
/// path, null `out_file`, or unknown mode; [`HOST_ERR_PERMISSION_DENIED`] when
/// denied or read-only refuses write/append; or the mapped `HOST_ERR_*` code.
pub type BnFileOpen = extern "C" fn(*mut c_void, *const c_char, i32, *mut u64) -> i32;

/// Reads up to `length` bytes (bounded by [`HOST_TRANSFER_MAX_BYTES`]) from an
/// open host file handle into `buffer`, writing the byte count read (`0` on
/// EOF) into `*out_read`.
///
/// Consumer: native providers reading from a handle opened with [`BnFileOpen`].
/// Ownership/lifetime: borrows `buffer` for the call and does not transfer
/// handle ownership.
/// Failure: sets `*out_read = 0` first; returns [`HOST_ERR_INVALID_INPUT`] on
/// null `out_read` or invalid `(buffer, length)`, [`HOST_ERR_BROKEN_PIPE`] for
/// an unknown/closed handle, or the mapped `HOST_ERR_*` code on I/O failure.
pub type BnFileRead = extern "C" fn(*mut c_void, u64, *mut u8, i64, *mut i64) -> i32;

/// Stages a new owner-only regular file for `path` under the live host
/// write policy and writes its host-owned handle into `*out_file`.
///
/// Consumer: native providers writing derived data that must never be left
/// partial (they take it back with [`BnFileDiscard`]).
/// Ownership/lifetime: as [`BnFileOpen`]; the handle belongs to the calling
/// library and counts in the library-file bound. Explicit `file_close`
/// publishes the output without replacement. Discard or shutdown removes
/// the stage without acting on the destination.
/// Failure: sets `*out_file = 0` before any check. Returns
/// [`HOST_ERR_INVALID_INPUT`] on a null/empty/invalid path or null `out_file`,
/// [`HOST_ERR_ALREADY_EXISTS`] when any entry (a symbolic link included) is at
/// `path`, [`HOST_ERR_PERMISSION_DENIED`] when the write policy refuses it,
/// [`HOST_ERR_OTHER`] past the bound (nothing created), or the mapped code.
pub type BnFileCreatePrivate = extern "C" fn(*mut c_void, *const c_char, *mut u64) -> i32;

/// Closes `file` and removes the file it names, when the calling library
/// created it with [`BnFileCreatePrivate`] and it is still open.
///
/// Consumer: native providers taking back a partial private file.
/// Ownership/lifetime: consumes the handle on success and on a failed removal.
/// Failure: [`HOST_ERR_BROKEN_PIPE`] for any other handle (opened with
/// `file_open`, unknown, closed, or another library's), closing and removing
/// nothing; the mapped `HOST_ERR_*` code when the removal fails after the close.
pub type BnFileDiscard = extern "C" fn(*mut c_void, u64) -> i32;

/// Answers with the live host file policy for `path`: read access when `write`
/// is `0`, write access when it is `1`.
///
/// Consumer: native providers whose own engine opens the file (an embedded
/// database with its own journal and lock files), so they apply the policy of
/// `HOST.FileSystem` before they open it.
/// Ownership/lifetime: opens, creates and keeps nothing; the answer holds for
/// the moment of the call.
/// Failure: [`HOST_ERR_INVALID_INPUT`] on a null/empty/invalid path or a
/// `write` other than `0` or `1`; [`HOST_ERR_PERMISSION_DENIED`] when the
/// program has no file-system access, the roots exclude the resolved path, or
/// a write is asked under a read-only policy.
pub type BnPathAuthorize = extern "C" fn(*mut c_void, *const c_char, i32) -> i32;

/// Seek origin constants for [`BnFileSeek`].
pub const BN_SEEK_START: i32 = 0;
pub const BN_SEEK_CURRENT: i32 = 1;
pub const BN_SEEK_END: i32 = 2;

/// Repositions an open host file handle and writes the new byte offset from the
/// start of the file into `*out_pos`.
///
/// Consumer: native providers performing random-access reads or writes on a
/// host-owned handle (e.g. ZIP central directory).
/// Failure: sets `*out_pos = 0` before any check; returns
/// [`HOST_ERR_INVALID_INPUT`] on null/unaligned `out_pos`, invalid `whence`, or
/// negative `offset` with [`BN_SEEK_START`]; [`HOST_ERR_BROKEN_PIPE`] for an
/// unknown, closed, or another library's handle; or the mapped `HOST_ERR_*`.
pub type BnFileSeek = extern "C" fn(*mut c_void, u64, i64, i32, *mut u64) -> i32;

/// Creates `path` and any missing parent directories under the live host write
/// policy without traversing symbolic links.
///
/// Consumer: native providers extracting directory trees under host policy.
/// Ownership/lifetime: consumes no file handle.
/// Failure: [`HOST_ERR_INVALID_INPUT`] on null/empty/invalid path;
/// [`HOST_ERR_PERMISSION_DENIED`] when the write policy refuses the path or
/// encounters a symlink; or the mapped `HOST_ERR_*`.
pub type BnDirCreateAll = extern "C" fn(*mut c_void, *const c_char) -> i32;

/// Stages a new owner-only regular file for `path` under the live host write
/// policy and writes its handle into `*out_file`. `replace = 0` matches
/// [`BnFileCreatePrivate`]; `replace = 1` atomically replaces an existing
/// regular file on `file_close` while still refusing symbolic links and
/// directories.
pub type BnFileCreateStaged = extern "C" fn(*mut c_void, *const c_char, i32, *mut u64) -> i32;

/// Writes the `index`-th directory in which a library that loads C shared
/// objects by name searches, as a host-owned `STRING`, into `*out`; the empty
/// text marks the end of the list.
///
/// Consumer: a native provider that calls C libraries the program names.
/// Ownership/lifetime: as [`BnStringNew`]; the caller releases the text.
/// Failure: [`HOST_ERR_INVALID_INPUT`] on a null `out` or a directory whose
/// name is not valid UTF-8 (`*out` null); [`HOST_ERR_OTHER`] otherwise.
pub type BnFfiPath = extern "C" fn(*mut c_void, u32, *mut *mut c_char) -> i32;

/// Calls an action with its word when the module copy of this call ends.
pub type BnCopyEndAction = extern "C" fn(u64);

/// Registers `action` to run with `data` when the module copy that makes this
/// call ends: a task or a library callback when it returns, the program at its
/// end.
///
/// Consumer: a native provider whose state names the copy that holds it
/// ([`bn_ctx::copy`]), as a lock does.
/// Ownership/lifetime: `data` is a word, not a pointer the host keeps alive;
/// the action runs once, on the thread of the copy, after its code.
/// Failure: [`HOST_ERR_INVALID_INPUT`] on a null `action`.
pub type BnCopyAtEnd = extern "C" fn(*mut c_void, Option<BnCopyEndAction>, u64) -> i32;

/// Writes the directory of the program, as a host-owned `STRING`, into `*out`:
/// that of the entry `.bn` file, or that of the compiled executable. The empty
/// text means a program with no file.
///
/// Consumer: a native provider that looks for a file beside the program.
/// Ownership/lifetime: as [`BnStringNew`]; the caller releases the text.
/// Failure: as [`BnFfiPath`].
pub type BnProgramDirectory = extern "C" fn(*mut c_void, *mut *mut c_char) -> i32;

/// Takes one place in the process's socket quota, for a socket the library is
/// about to open.
///
/// Consumer: a native provider that opens sockets itself.
/// Ownership/lifetime: the place is held until [`BnSocketRelease`]. Both slots
/// ignore the host context, may be called on any thread and outside a library
/// call, and stay valid for the life of the process.
/// Failure: [`HOST_ERR_OTHER`] when no place is free.
pub type BnSocketReserve = extern "C" fn(*mut c_void) -> i32;

/// Gives back one place [`BnSocketReserve`] took, once its socket is closed.
pub type BnSocketRelease = extern "C" fn(*mut c_void) -> i32;

/// ARC identity of the borrowed region at a binding parameter index, or zero.
pub type BnBorrowedRegionId = extern "C" fn(*mut c_void, u32) -> u64;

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
    pub string_bytes: BnStringBytes,
    pub string_new: BnStringNew,
    pub string_release: BnStringRelease,
    pub file_open: BnFileOpen,
    pub file_read: BnFileRead,
    pub file_create_private: BnFileCreatePrivate,
    pub file_discard: BnFileDiscard,
    pub path_authorize: BnPathAuthorize,
    pub file_seek: BnFileSeek,
    pub dir_create_all: BnDirCreateAll,
    pub file_create_staged: BnFileCreateStaged,
    pub ffi_path: BnFfiPath,
    pub copy_at_end: BnCopyAtEnd,
    pub program_directory: BnProgramDirectory,
    pub socket_reserve: BnSocketReserve,
    pub socket_release: BnSocketRelease,
    pub borrowed_region_id: BnBorrowedRegionId,
}

/// Validates that a host table at `host_abi_version` with readable byte size
/// `host_size` serves [`ABI_VERSION`] and contains a slot ending at `slot_end`.
#[must_use]
pub const fn host_table_has_slot(host_abi_version: u32, host_size: u32, slot_end: usize) -> bool {
    host_abi_version == ABI_VERSION && (host_size as usize) >= slot_end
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
    /// The id of the module copy that makes the call, as an address nobody may
    /// read: two calls of one copy have the same, no other copy ever has it.
    /// Null from a host without module copies.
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
            domain: std::ptr::null_mut(),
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
        string_bytes: BnStringBytes,
        string_new: BnStringNew,
        string_release: BnStringRelease,
        file_open: BnFileOpen,
        file_read: BnFileRead,
        file_create_private: BnFileCreatePrivate,
        file_discard: BnFileDiscard,
        path_authorize: BnPathAuthorize,
        file_seek: BnFileSeek,
        dir_create_all: BnDirCreateAll,
        file_create_staged: BnFileCreateStaged,
        ffi_path: BnFfiPath,
        copy_at_end: BnCopyAtEnd,
        program_directory: BnProgramDirectory,
        socket_reserve: BnSocketReserve,
        socket_release: BnSocketRelease,
        borrowed_region_id: BnBorrowedRegionId,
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
            string_bytes,
            string_new,
            string_release,
            file_open,
            file_read,
            file_create_private,
            file_discard,
            path_authorize,
            file_seek,
            dir_create_all,
            file_create_staged,
            ffi_path,
            copy_at_end,
            program_directory,
            socket_reserve,
            socket_release,
            borrowed_region_id,
        }
    }
}

impl bn_ctx {
    /// A context at version 0, with no module copy ([`Self::of_copy`]).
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

    /// The same context for a call of the module copy `id`.
    #[must_use]
    pub fn of_copy(mut self, id: u64) -> Self {
        self.copy = std::ptr::without_provenance_mut(usize::try_from(id).unwrap_or(0));
        self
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

#[cfg(test)]
mod lib_tests;
