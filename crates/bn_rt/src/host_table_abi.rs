// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `bn_host_v1` table both backends serve.
//!
//! A native library reaches the host only through this table. The entries
//! here check and convert the C arguments, run under the panic boundary and
//! turn an `io::Error` into its `HOST_ERR_*` status. What stands behind them
//! is the backend's, through [`HostServices`]: its policy, its console, where
//! its file table lives, its callback invoker and its ARC core.
//!
//! Reentrancy: an entry borrows the services only for a step that calls
//! nothing outside the host. `invoke` takes the invoker out before it runs BN
//! code, and `arc_release` runs a library destructor between two borrows, so a
//! library that calls this table again from there never meets a live borrow.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use bn_abi::{BN_OK, BnLibraryDestructor, HOST_ERR_OTHER, bn_host_v1};

use crate::ffi_boundary_abi::guarded;
use crate::policy::{POLICY_CONSOLE, POLICY_FILESYSTEM};
use crate::secure_fs::OpenMode;

/// A host callback refused the operation.
pub const HOST_REFUSED: i32 = 1;
/// An ARC service succeeded (`bn_host_v1` contract).
pub const ARC_OK: i32 = 0;
/// An ARC service failed (`bn_host_v1` contract).
pub const ARC_FAILED: i32 = -1;
/// Capability a descriptor names with `uses Console`.
const CAPABILITY_CONSOLE: &str = "Console";
/// Capability a descriptor names with `uses FileSystem`.
const CAPABILITY_FILESYSTEM: &str = "FileSystem";
/// Most arguments one `invoke` passes to a callback.
const INVOKE_ARGUMENTS_MAX: usize = 256;
/// The handle `arc_register` returns when it registers nothing, and that
/// `arc_resolve` never resolves.
pub const NO_HANDLE: u64 = 0;
/// The file slot a failed open leaves; `0` is never a file handle.
const NO_FILE: u64 = 0;
/// The first file handle a table gives out.
const FIRST_FILE: u64 = 1;
/// The byte count a failed read leaves.
const NOTHING_READ: i64 = 0;
/// The clock a `timestamp_ms` that panicked returns.
const NO_TIMESTAMP: i64 = 0;

/// What dropping one strong reference left to do.
#[derive(Debug)]
pub enum ArcRelease {
    /// Finished, with this `bn_host_v1` status.
    Done(i32),
    /// The last reference of a library object went: the table runs its
    /// destructor outside the services, then calls
    /// [`HostServices::arc_destroyed`].
    Destroy {
        destructor: Option<BnLibraryDestructor>,
        payload: u64,
    },
}

/// What a backend supplies behind the host table.
pub trait HostServices {
    /// The callback invoker of a library call (`invoke`).
    type Invoker: FnMut(u64, &[u64]) -> i32;

    /// Runs `body` with the services behind `host`.
    ///
    /// # Safety
    ///
    /// `host` is the host context published beside a table built by
    /// [`table::<Self>`](table), and the backend keeps it alive for the call.
    /// `body` calls nothing outside the host, so no other borrow of the
    /// services exists while it runs.
    #[allow(
        unsafe_code,
        reason = "the host context is a raw pointer the library passes back"
    )]
    unsafe fn with_context<T>(host: *mut c_void, body: impl FnOnce(&mut Self) -> T) -> T;

    /// Whether the policy grants `capability` (a `POLICY_*` bit).
    fn allows(&self, capability: u64) -> bool;
    /// Whether the policy grants any file-system access.
    fn allows_filesystem(&self) -> bool;
    /// Writes exactly `bytes` to the console.
    ///
    /// # Errors
    ///
    /// The console write failed.
    fn console_write(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Flushes the console.
    ///
    /// # Errors
    ///
    /// The flush failed.
    fn console_flush(&mut self) -> io::Result<()>;
    /// Opens `path` under the policy's file-system rules.
    ///
    /// # Errors
    ///
    /// The policy refuses the path, or the open failed.
    fn open_path(&self, path: &Path, mode: OpenMode) -> io::Result<File>;
    /// Stages a new owner-only regular file under the policy's write rules.
    /// When `replace` is `true`, publication replaces an existing regular file.
    ///
    /// # Errors
    ///
    /// An entry is already there (when `!replace`), the target is non-regular,
    /// the policy refuses the path, or the create failed.
    fn create_staged_path(
        &self,
        path: &Path,
        replace: bool,
    ) -> io::Result<(File, crate::secure_fs::PrivateOutput)>;
    /// Creates `path` and any missing parent directories under the policy's
    /// write rules without following symbolic links.
    ///
    /// # Errors
    ///
    /// The policy refuses the path or directory creation failed.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
    /// Publishes a staged output under the current filesystem policy.
    ///
    /// # Errors
    /// The destination is refused, occupied, or cannot be published atomically.
    fn publish_private_path(
        &self,
        path: &Path,
        file: File,
        output: crate::secure_fs::PrivateOutput,
    ) -> io::Result<()>;
    /// Whether the policy lets a library read the absolute `path`, or write it
    /// when `write` (`path_authorize`); nothing is opened.
    ///
    /// # Errors
    ///
    /// `PermissionDenied` when the policy refuses the path.
    fn authorize_path(&self, path: &Path, write: bool) -> io::Result<()>;
    /// The `index`-th directory a library searches for a C shared object it
    /// loads by name (`ffi_path`), or `None` past the last one.
    fn ffi_path(&self, index: usize) -> Option<PathBuf>;
    /// The directory of the program (`program_directory`), or `None` for a
    /// program with no file.
    fn program_directory(&self) -> Option<PathBuf>;
    /// Runs `body` with this host's file table and the owner of the call:
    /// the archive of the calling library (empty outside a library call).
    fn with_files<T>(&mut self, body: impl FnOnce(&mut HostFiles, &[u8]) -> T) -> T;
    /// The clock a library reads, in milliseconds since the Unix epoch.
    fn timestamp_ms(&mut self) -> i64;
    /// Takes the invoker out for one callback, or `None` without one.
    fn take_invoker(&mut self) -> Option<Self::Invoker>;
    /// Puts back the invoker `take_invoker` gave.
    fn restore_invoker(&mut self, invoker: Self::Invoker);
    /// Registers a library payload; its handle, or `0`.
    fn arc_register(
        &mut self,
        class: String,
        address: u64,
        destructor: Option<BnLibraryDestructor>,
    ) -> u64;
    /// The payload address of `handle` when it is a live object of `class`.
    fn arc_resolve(&mut self, handle: u64, class: &str) -> Option<u64>;
    /// One more strong reference: [`ARC_OK`] or [`ARC_FAILED`].
    fn arc_retain(&mut self, handle: u64) -> i32;
    /// One strong reference fewer.
    fn arc_release(&mut self, handle: u64) -> ArcRelease;
    /// Ends an object whose library destructor ran: [`ARC_OK`] or [`ARC_FAILED`].
    fn arc_destroyed(&mut self, handle: u64) -> i32;
    /// Keeps the detail of a failure the table reports only as a status.
    fn keep_error(&mut self, error: io::Error) {
        drop(error);
    }
}

/// The host table served by `S`.
#[must_use]
pub const fn table<S: HostServices>() -> bn_host_v1 {
    bn_host_v1::new(
        allows::<S>,
        console_write::<S>,
        console_flush::<S>,
        file_open::<S>,
        file_write::<S>,
        file_close::<S>,
        timestamp::<S>,
        invoke::<S>,
        arc_register::<S>,
        arc_resolve::<S>,
        arc_retain::<S>,
        arc_release::<S>,
        host_string_bytes,
        host_string_new,
        host_string_release,
        file_open_mode::<S>,
        file_read::<S>,
        file_create_private::<S>,
        file_discard::<S>,
        path_authorize::<S>,
        file_seek::<S>,
        dir_create_all::<S>,
        file_create_staged::<S>,
        ffi_path::<S>,
        crate::copy_end_abi::copy_at_end,
        program_directory::<S>,
        crate::socket_quota_abi::socket_reserve,
        crate::socket_quota_abi::socket_release,
    )
}

/// The files a host opened for libraries, by handle. Each file sits behind
/// its own lock: a write holds that file only, never the table, so a slow
/// write does not stall the other files.
#[derive(Debug)]
pub struct HostFiles {
    next: u64,
    files: HashMap<u64, OpenFile>,
    /// Places held for files being opened: counted against the bound so two
    /// concurrent opens cannot both pass it.
    reserved: usize,
}

/// The most library files a program holds open at once, all libraries
/// together (value-memory-abi.md).
pub const MAX_OPEN_LIBRARY_FILES: usize = 256;

/// A file of the table and the library that opened it.
#[derive(Debug)]
struct OpenFile {
    owner: Box<[u8]>,
    file: Arc<Mutex<Option<File>>>,
    private: Option<(PathBuf, crate::secure_fs::PrivateOutput)>,
}

impl OpenFile {
    fn take_file(&self) -> Option<File> {
        self.file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        drop(self.take_file());
    }
}

impl Default for HostFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl HostFiles {
    #[must_use]
    pub fn new() -> Self {
        Self {
            next: FIRST_FILE,
            files: HashMap::new(),
            reserved: 0,
        }
    }

    /// Closes every file of the table.
    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// Holds a place for one more file, before it is opened.
    ///
    /// # Errors
    ///
    /// The program already holds [`MAX_OPEN_LIBRARY_FILES`] (open or being opened).
    pub(crate) fn reserve(&mut self) -> io::Result<()> {
        if self.files.len().saturating_add(self.reserved) >= MAX_OPEN_LIBRARY_FILES {
            return Err(io::Error::other(bn_catalog::text(
                "file",
                "library.open_files_bound.message",
            )));
        }
        self.reserved += 1;
        Ok(())
    }

    /// Gives back a place [`HostFiles::reserve`] held, when the open failed.
    pub(crate) fn unreserve(&mut self) {
        self.reserved = self.reserved.saturating_sub(1);
    }

    /// Keeps `file` for `owner` and gives its handle.
    pub(crate) fn insert_for(&mut self, owner: &[u8], file: File) -> io::Result<u64> {
        self.insert_entry(owner, file, None)
    }

    /// Keeps a private file created at `path` for `owner` and gives its handle.
    pub(crate) fn insert_private_for(
        &mut self,
        owner: &[u8],
        file: File,
        path: PathBuf,
        output: crate::secure_fs::PrivateOutput,
    ) -> io::Result<u64> {
        self.insert_entry(owner, file, Some((path, output)))
    }

    fn insert_entry(
        &mut self,
        owner: &[u8],
        file: File,
        private: Option<(PathBuf, crate::secure_fs::PrivateOutput)>,
    ) -> io::Result<u64> {
        if self.files.len() >= MAX_OPEN_LIBRARY_FILES {
            return Err(io::Error::other(bn_catalog::text(
                "file",
                "library.open_files_bound.message",
            )));
        }
        let handle = self.next;
        let Some(next) = handle.checked_add(1) else {
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        };
        self.next = next;
        let open = OpenFile {
            owner: owner.into(),
            file: Arc::new(Mutex::new(Some(file))),
            private,
        };
        drop(self.files.insert(handle, open));
        Ok(handle)
    }

    /// The file behind `handle`, when `owner` opened it: another library's
    /// handle is unknown to the caller.
    pub(crate) fn get_for(&self, owner: &[u8], handle: u64) -> Option<Arc<Mutex<Option<File>>>> {
        self.files
            .get(&handle)
            .filter(|open| *open.owner == *owner)
            .map(|open| Arc::clone(&open.file))
    }

    /// Takes `handle` out of the table when `owner` created it with
    /// `file_create_private`, giving back the staged output; any other handle is
    /// left as it is.
    fn discard_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile> {
        let open = self.files.get(&handle)?;
        if *open.owner != *owner || open.private.is_none() {
            return None;
        }
        self.files.remove(&handle)
    }

    /// Closes `handle` when `owner` opened it.
    fn remove_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile> {
        self.get_for(owner, handle)?;
        self.files.remove(&handle)
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, file: File) -> io::Result<u64> {
        self.insert_for(&[], file)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, handle: u64) -> Option<Arc<Mutex<Option<File>>>> {
        self.get_for(&[], handle)
    }

    #[cfg(test)]
    fn remove(&mut self, handle: u64) -> bool {
        self.remove_for(&[], handle).is_some()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.files.len()
    }
}

/// Runs `body` with the services behind `host`.
#[allow(
    unsafe_code,
    reason = "the host context a library passes back is the one published with this table"
)]
fn with_services<S: HostServices, T>(host: *mut c_void, body: impl FnOnce(&mut S) -> T) -> T {
    // SAFETY: a library calls this table only with the host context of the
    // `bn_ctx` it was given, which the backend keeps alive for the call. The
    // entries below call nothing outside the host inside `body`.
    unsafe { S::with_context(host, body) }
}

/// Reports `error` as its status, letting the backend keep the detail.
fn fail<S: HostServices>(host: *mut c_void, error: io::Error) -> i32 {
    let status = bn_abi::host_status_from_io_error(&error);
    with_services::<S, _>(host, |services| services.keep_error(error));
    status
}

fn finish<S: HostServices>(host: *mut c_void, outcome: io::Result<()>) -> i32 {
    match outcome {
        Ok(()) => BN_OK,
        Err(error) => fail::<S>(host, error),
    }
}

fn error(kind: io::ErrorKind) -> io::Error {
    io::Error::from(kind)
}

/// Writes `value` into a caller-owned slot; `false` when the slot is null or
/// misaligned.
///
/// # Safety
///
/// A non-null `slot` is valid for a write of `T` for the call.
#[allow(
    unsafe_code,
    reason = "writes a caller-owned out slot after checking it"
)]
unsafe fn write_slot<T>(slot: *mut T, value: T) -> bool {
    if slot.is_null() || !slot.is_aligned() {
        return false;
    }
    // SAFETY: `slot` is non-null and aligned; the caller guarantees the rest.
    unsafe { slot.write(value) };
    true
}

/// Converts an ABI open mode into an [`OpenMode`].
const fn open_mode_from_abi(mode: i32) -> Option<OpenMode> {
    match mode {
        bn_abi::BN_FILE_OPEN_READ => Some(OpenMode::Read),
        bn_abi::BN_FILE_OPEN_WRITE => Some(OpenMode::Write),
        bn_abi::BN_FILE_OPEN_APPEND => Some(OpenMode::Append),
        _ => None,
    }
}

#[allow(unsafe_code, reason = "reads the bounded capability name")]
extern "C" fn allows<S: HostServices>(host: *mut c_void, capability: *const c_char) -> i32 {
    guarded(HOST_REFUSED, || {
        // SAFETY: `capability` is a NUL-terminated C string from the library call.
        let Some(name) = (unsafe { bn_abi::bounded_text(capability) }) else {
            return HOST_REFUSED;
        };
        let granted = with_services::<S, _>(host, |services| match name.as_str() {
            CAPABILITY_CONSOLE => services.allows(POLICY_CONSOLE),
            CAPABILITY_FILESYSTEM => services.allows_filesystem(),
            _ => false,
        });
        if granted { BN_OK } else { HOST_REFUSED }
    })
}

#[allow(unsafe_code, reason = "reads the console bytes the library lends")]
extern "C" fn console_write<S: HostServices>(
    host: *mut c_void,
    bytes: *const u8,
    length: i64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let outcome = with_services::<S, _>(host, |services| {
            if !services.allows(POLICY_CONSOLE) {
                return Err(error(io::ErrorKind::PermissionDenied));
            }
            // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
            let slice = unsafe { bn_abi::transfer_slice(bytes, length) }
                .ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
            services.console_write(slice)
        });
        finish::<S>(host, outcome)
    })
}

extern "C" fn console_flush<S: HostServices>(host: *mut c_void) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let outcome = with_services::<S, _>(host, |services| {
            if !services.allows(POLICY_CONSOLE) {
                return Err(error(io::ErrorKind::PermissionDenied));
            }
            services.console_flush()
        });
        finish::<S>(host, outcome)
    })
}

/// How a library asks for a file.
#[derive(Clone, Copy)]
enum Opening {
    /// `file_open_mode`: an open in one mode.
    Mode(OpenMode),
    /// `file_create_private` / `file_create_staged`: a staged owner-only file
    /// that `file_discard` can take back and `file_close` publishes atomically.
    Staged { replace: bool },
}

fn open_file<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    mode: i32,
) -> io::Result<u64> {
    let mode = open_mode_from_abi(mode).ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
    open_entry::<S>(host, path, Opening::Mode(mode))
}

#[allow(unsafe_code, reason = "reads the bounded path")]
fn open_entry<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    opening: Opening,
) -> io::Result<u64> {
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let text = unsafe { bn_abi::bounded_non_empty_text(path) }
        .ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
    let requested = PathBuf::from(text);
    // A staged file is remembered by its absolute path, fixed now, so a later
    // change of the current directory never redirects `file_close` or `file_discard`.
    let path = match opening {
        Opening::Mode(_) => requested,
        Opening::Staged { .. } => std::path::absolute(&requested)?,
    };
    with_services::<S, _>(host, |services| {
        if !services.allows(POLICY_FILESYSTEM) {
            return Err(error(io::ErrorKind::PermissionDenied));
        }
        services.with_files(|files, _| files.reserve())?;
        let opened = match opening {
            Opening::Mode(mode) => services.open_path(&path, mode).map(|file| (file, None)),
            Opening::Staged { replace } => services
                .create_staged_path(&path, replace)
                .map(|(file, stage)| (file, Some(stage))),
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(failure) => {
                services.with_files(|files, _| files.unreserve());
                return Err(failure);
            }
        };
        let (file, stage) = opened;
        services.with_files(|files, owner| {
            files.unreserve();
            match stage {
                None => files.insert_for(owner, file),
                Some(stage) => files.insert_private_for(owner, file, path, stage),
            }
        })
    })
}

#[allow(unsafe_code, reason = "writes the file handle into the caller's slot")]
extern "C" fn file_open_mode<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    mode: i32,
    file: *mut u64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        // SAFETY: `file` is the library's out slot for this call.
        if !unsafe { write_slot(file, NO_FILE) } {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        }
        match open_file::<S>(host, path, mode) {
            Ok(handle) => {
                // SAFETY: `file` was checked above; the library owns it for the call.
                let _ = unsafe { write_slot(file, handle) };
                BN_OK
            }
            Err(failure) => fail::<S>(host, failure),
        }
    })
}

extern "C" fn file_open<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    file: *mut u64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        file_open_mode::<S>(host, path, bn_abi::BN_FILE_OPEN_APPEND, file)
    })
}

#[allow(unsafe_code, reason = "writes the file handle into the caller's slot")]
extern "C" fn file_create_private<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    file: *mut u64,
) -> i32 {
    file_create_staged::<S>(host, path, 0, file)
}

#[allow(unsafe_code, reason = "writes the file handle into the caller's slot")]
extern "C" fn file_create_staged<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    replace: i32,
    file: *mut u64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        // SAFETY: `file` is the library's out slot for this call.
        if !unsafe { write_slot(file, NO_FILE) } {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        }
        let Some(replace) = access_from_abi(replace) else {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        };
        match open_entry::<S>(host, path, Opening::Staged { replace }) {
            Ok(handle) => {
                // SAFETY: `file` was checked above; the library owns it for the call.
                let _ = unsafe { write_slot(file, handle) };
                BN_OK
            }
            Err(failure) => fail::<S>(host, failure),
        }
    })
}

fn seek_from_abi(offset: i64, whence: i32) -> Option<io::SeekFrom> {
    match whence {
        bn_abi::BN_SEEK_START => u64::try_from(offset).ok().map(io::SeekFrom::Start),
        bn_abi::BN_SEEK_CURRENT => Some(io::SeekFrom::Current(offset)),
        bn_abi::BN_SEEK_END => Some(io::SeekFrom::End(offset)),
        _ => None,
    }
}

#[allow(
    unsafe_code,
    reason = "writes the resulting file position into the caller's slot"
)]
extern "C" fn file_seek<S: HostServices>(
    host: *mut c_void,
    file: u64,
    offset: i64,
    whence: i32,
    out_pos: *mut u64,
) -> i32 {
    use std::io::Seek as _;

    guarded(HOST_ERR_OTHER, || {
        // SAFETY: `out_pos` is the library's out slot for this call.
        if !unsafe { write_slot(out_pos, 0) } {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        }
        let Some(target) = seek_from_abi(offset, whence) else {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        };
        let handle = match open_handle::<S>(host, file) {
            Ok(handle) => handle,
            Err(failure) => return fail::<S>(host, failure),
        };
        let mut guard = handle.lock().unwrap_or_else(PoisonError::into_inner);
        let outcome = match guard.as_mut() {
            Some(opened) => opened.seek(target),
            None => Err(error(io::ErrorKind::BrokenPipe)),
        };
        match outcome {
            Ok(pos) => {
                // SAFETY: `out_pos` was validated above; the library owns it for the call.
                let _ = unsafe { write_slot(out_pos, pos) };
                BN_OK
            }
            Err(failure) => fail::<S>(host, failure),
        }
    })
}

#[allow(unsafe_code, reason = "reads the bounded path")]
fn dir_create_entry<S: HostServices>(host: *mut c_void, path: *const c_char) -> io::Result<()> {
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let text = unsafe { bn_abi::bounded_non_empty_text(path) }
        .ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
    let path = std::path::absolute(PathBuf::from(text))?;
    with_services::<S, _>(host, |services| {
        if !services.allows(POLICY_FILESYSTEM) {
            return Err(error(io::ErrorKind::PermissionDenied));
        }
        services.create_dir_all(&path)
    })
}

extern "C" fn dir_create_all<S: HostServices>(host: *mut c_void, path: *const c_char) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let outcome = dir_create_entry::<S>(host, path);
        finish::<S>(host, outcome)
    })
}

extern "C" fn file_discard<S: HostServices>(host: *mut c_void, file: u64) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        // The entry leaves the table (closing the file once no read or write
        // holds it) before the path is removed.
        let Some(mut opened) = with_services::<S, _>(host, |services| {
            services.with_files(|files, owner| files.discard_for(owner, file))
        }) else {
            return fail::<S>(host, error(io::ErrorKind::BrokenPipe));
        };
        drop(opened.take_file());
        let outcome = opened
            .private
            .take()
            .ok_or_else(|| error(io::ErrorKind::BrokenPipe))
            .and_then(|(_, stage)| stage.discard());
        finish::<S>(host, outcome)
    })
}

/// The `write` argument of `path_authorize`: `0` read, `1` write.
fn access_from_abi(write: i32) -> Option<bool> {
    match write {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[allow(unsafe_code, reason = "reads the bounded path")]
fn authorize_entry<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    write: i32,
) -> io::Result<()> {
    let write = access_from_abi(write).ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
    // SAFETY: `path` is a NUL-terminated C string from the library call.
    let text = unsafe { bn_abi::bounded_non_empty_text(path) }
        .ok_or_else(|| error(io::ErrorKind::InvalidInput))?;
    // Resolved against the current directory now, as `HOST.FileSystem` does.
    let path = std::path::absolute(PathBuf::from(text))?;
    with_services::<S, _>(host, |services| {
        if !services.allows(POLICY_FILESYSTEM) {
            return Err(error(io::ErrorKind::PermissionDenied));
        }
        services.authorize_path(&path, write)
    })
}

extern "C" fn path_authorize<S: HostServices>(
    host: *mut c_void,
    path: *const c_char,
    write: i32,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let outcome = authorize_entry::<S>(host, path, write);
        finish::<S>(host, outcome)
    })
}

fn read_into(opened: &mut File, buffer: &mut [u8]) -> io::Result<i64> {
    if buffer.is_empty() {
        return Ok(NOTHING_READ);
    }
    let count = opened.read(buffer)?;
    i64::try_from(count).map_err(|_| error(io::ErrorKind::InvalidInput))
}

fn open_handle<S: HostServices>(
    host: *mut c_void,
    file: u64,
) -> io::Result<Arc<Mutex<Option<File>>>> {
    with_services::<S, _>(host, |services| {
        services.with_files(|files, owner| files.get_for(owner, file))
    })
    .ok_or_else(|| error(io::ErrorKind::BrokenPipe))
}

#[allow(
    unsafe_code,
    reason = "fills the library's read buffer and its out_read slot"
)]
extern "C" fn file_read<S: HostServices>(
    host: *mut c_void,
    file: u64,
    buffer: *mut u8,
    length: i64,
    out_read: *mut i64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        // SAFETY: `out_read` is the library's out slot for this call.
        if !unsafe { write_slot(out_read, NOTHING_READ) } {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        }
        // SAFETY: `buffer` is valid for writes of `length` bytes when non-null and positive.
        let Some(slice) = (unsafe { bn_abi::transfer_slice_mut(buffer, length) }) else {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        };
        let read = open_handle::<S>(host, file).and_then(|opened| {
            let mut opened = opened.lock().unwrap_or_else(PoisonError::into_inner);
            read_into(
                opened
                    .as_mut()
                    .ok_or_else(|| error(io::ErrorKind::BrokenPipe))?,
                slice,
            )
        });
        match read {
            Ok(count) => {
                // SAFETY: `out_read` was checked above; the library owns it for the call.
                let _ = unsafe { write_slot(out_read, count) };
                BN_OK
            }
            Err(failure) => fail::<S>(host, failure),
        }
    })
}

#[allow(unsafe_code, reason = "reads the bytes the library lends")]
extern "C" fn file_write<S: HostServices>(
    host: *mut c_void,
    file: u64,
    bytes: *const u8,
    length: i64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
        let Some(slice) = (unsafe { bn_abi::transfer_slice(bytes, length) }) else {
            return fail::<S>(host, error(io::ErrorKind::InvalidInput));
        };
        let written = open_handle::<S>(host, file).and_then(|opened| {
            let mut opened = opened.lock().unwrap_or_else(PoisonError::into_inner);
            opened
                .as_mut()
                .ok_or_else(|| error(io::ErrorKind::BrokenPipe))?
                .write_all(slice)
        });
        finish::<S>(host, written)
    })
}

extern "C" fn file_close<S: HostServices>(host: *mut c_void, file: u64) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let Some(mut opened) = with_services::<S, _>(host, |services| {
            services.with_files(|files, owner| files.remove_for(owner, file))
        }) else {
            return HOST_REFUSED;
        };
        let file = opened.take_file();
        let outcome = match opened.private.take() {
            None => Ok(()),
            Some((path, stage)) => with_services::<S, _>(host, |services| {
                if !services.allows(POLICY_FILESYSTEM) {
                    return Err(error(io::ErrorKind::PermissionDenied));
                }
                services.publish_private_path(
                    &path,
                    file.ok_or_else(|| error(io::ErrorKind::BrokenPipe))?,
                    stage,
                )
            }),
        };
        finish::<S>(host, outcome)
    })
}

extern "C" fn timestamp<S: HostServices>(host: *mut c_void) -> i64 {
    guarded(NO_TIMESTAMP, || {
        with_services::<S, _>(host, S::timestamp_ms)
    })
}

/// Puts the invoker back when `invoke` returns or unwinds.
struct RestoreInvoker<S: HostServices> {
    host: *mut c_void,
    invoker: Option<S::Invoker>,
}

impl<S: HostServices> Drop for RestoreInvoker<S> {
    fn drop(&mut self) {
        if let Some(invoker) = self.invoker.take() {
            with_services::<S, _>(self.host, |services| services.restore_invoker(invoker));
        }
    }
}

/// The arguments of one `invoke`; `None` when there are too many or the
/// pointer is misaligned.
///
/// # Safety
///
/// A non-null `arguments` with a positive `count` addresses `count`
/// readable values for the call.
#[allow(unsafe_code, reason = "reads the callback's argument slice")]
unsafe fn invoke_arguments<'a>(arguments: *const u64, count: i64) -> Option<&'a [u64]> {
    if arguments.is_null() || count <= 0 {
        return Some(&[]);
    }
    let length = usize::try_from(count)
        .ok()
        .filter(|length| *length <= INVOKE_ARGUMENTS_MAX)?;
    if !arguments.is_aligned() {
        return None;
    }
    // SAFETY: `arguments` is non-null and aligned; the caller guarantees `length` values.
    Some(unsafe { std::slice::from_raw_parts(arguments, length) })
}

#[allow(unsafe_code, reason = "reads the callback's argument slice")]
extern "C" fn invoke<S: HostServices>(
    host: *mut c_void,
    callback: u64,
    arguments: *const u64,
    count: i64,
) -> i32 {
    guarded(HOST_REFUSED, || {
        // The invoker runs BN code that may call this table again: take it
        // out so no borrow of the services is held while it runs.
        let Some(invoker) = with_services::<S, _>(host, S::take_invoker) else {
            return HOST_REFUSED;
        };
        let mut restore = RestoreInvoker::<S> {
            host,
            invoker: Some(invoker),
        };
        // SAFETY: the library passes `count` arguments at `arguments`.
        let Some(arguments) = (unsafe { invoke_arguments(arguments, count) }) else {
            return HOST_REFUSED;
        };
        restore
            .invoker
            .as_mut()
            .map_or(HOST_REFUSED, |invoker| invoker(callback, arguments))
    })
}

#[allow(unsafe_code, reason = "reads the bounded class name")]
extern "C" fn arc_register<S: HostServices>(
    host: *mut c_void,
    class: *const c_char,
    payload: *mut c_void,
    destructor: Option<BnLibraryDestructor>,
) -> u64 {
    guarded(NO_HANDLE, || {
        // SAFETY: `class` is a NUL-terminated C string from the library call.
        let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
            return NO_HANDLE;
        };
        let Ok(address) = u64::try_from(payload.expose_provenance()) else {
            return NO_HANDLE;
        };
        with_services::<S, _>(host, |services| {
            services.arc_register(class, address, destructor)
        })
    })
}

#[allow(unsafe_code, reason = "reads the bounded class name")]
extern "C" fn arc_resolve<S: HostServices>(
    host: *mut c_void,
    handle: u64,
    class: *const c_char,
) -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        if handle == NO_HANDLE {
            return std::ptr::null_mut();
        }
        // SAFETY: `class` is a NUL-terminated C string from the library call.
        let Some(class) = (unsafe { bn_abi::bounded_non_empty_text(class) }) else {
            return std::ptr::null_mut();
        };
        with_services::<S, _>(host, |services| services.arc_resolve(handle, &class))
            .map_or(std::ptr::null_mut(), bn_abi::payload_ptr)
    })
}

extern "C" fn arc_retain<S: HostServices>(host: *mut c_void, handle: u64) -> i32 {
    guarded(ARC_FAILED, || {
        with_services::<S, _>(host, |services| services.arc_retain(handle))
    })
}

extern "C" fn arc_release<S: HostServices>(host: *mut c_void, handle: u64) -> i32 {
    guarded(ARC_FAILED, || {
        match with_services::<S, _>(host, |services| services.arc_release(handle)) {
            ArcRelease::Done(status) => status,
            ArcRelease::Destroy {
                destructor,
                payload,
            } => {
                // Outside the services: the destructor may call this table again.
                bn_abi::run_library_destructor(destructor, payload);
                with_services::<S, _>(host, |services| services.arc_destroyed(handle))
            }
        }
    })
}

/// Host-table `string_bytes` implementation shared by `bnc` and `bni`.
#[allow(
    unsafe_code,
    reason = "reads a borrowed BN STRING header and writes byte view into caller-owned out slots"
)]
extern "C" fn host_string_bytes(
    _host: *mut c_void,
    text: *const c_char,
    out_bytes: *mut *const u8,
    out_len: *mut u64,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        if !out_bytes.is_null() {
            // SAFETY: `out_bytes` was checked non-null and is owned by the caller.
            unsafe { out_bytes.write(std::ptr::null()) };
        }
        if !out_len.is_null() {
            // SAFETY: `out_len` was checked non-null and is owned by the caller.
            unsafe { out_len.write(0) };
        }
        if out_bytes.is_null() || out_len.is_null() {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        }
        let Some(bytes) = crate::string::slice_from_raw(text) else {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        };
        if std::str::from_utf8(bytes).is_err() {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        }
        let Ok(len) = u64::try_from(bytes.len()) else {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        };
        // SAFETY: `out_bytes` was checked non-null and is owned by the caller.
        unsafe { out_bytes.write(bytes.as_ptr()) };
        // SAFETY: `out_len` was checked non-null and is owned by the caller.
        unsafe { out_len.write(len) };
        BN_OK
    })
}

/// Host-table `string_new` implementation shared by `bnc` and `bni`.
#[allow(
    unsafe_code,
    reason = "validates bounded UTF-8 bytes and writes a host-owned STRING pointer into caller-owned slot"
)]
extern "C" fn host_string_new(
    _host: *mut c_void,
    bytes: *const u8,
    length: i64,
    out: *mut *mut c_char,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        if out.is_null() {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        }
        // SAFETY: `out` was checked non-null and is owned by the caller.
        unsafe { out.write(std::ptr::null_mut()) };
        // SAFETY: `bytes` is valid for `length` bytes when non-null and positive.
        let Some(slice) = (unsafe { bn_abi::string_slice(bytes, length) }) else {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        };
        if std::str::from_utf8(slice).is_err() {
            return bn_abi::HOST_ERR_INVALID_INPUT;
        }
        let allocated = crate::string::c_string_from_bytes(slice);
        if allocated.is_null() {
            return bn_abi::HOST_ERR_OTHER;
        }
        // SAFETY: `out` was checked non-null and is owned by the caller.
        unsafe { out.write(allocated) };
        BN_OK
    })
}

/// `ffi_path`: one search directory as a `STRING`, empty past the last one. A
/// directory whose name is not UTF-8 is refused by `host_string_new`.
extern "C" fn ffi_path<S: HostServices>(
    host: *mut c_void,
    index: u32,
    out: *mut *mut c_char,
) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let directory = usize::try_from(index)
            .ok()
            .and_then(|index| with_services::<S, _>(host, |services| services.ffi_path(index)))
            .unwrap_or_default();
        directory_text(host, &directory, out)
    })
}

/// `program_directory`: a `STRING`, empty for a program with no file.
extern "C" fn program_directory<S: HostServices>(host: *mut c_void, out: *mut *mut c_char) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        let directory = with_services::<S, _>(host, |services| services.program_directory())
            .unwrap_or_default();
        directory_text(host, &directory, out)
    })
}

fn directory_text(host: *mut c_void, directory: &Path, out: *mut *mut c_char) -> i32 {
    let text = directory.as_os_str().as_encoded_bytes();
    let Ok(length) = i64::try_from(text.len()) else {
        return bn_abi::HOST_ERR_INVALID_INPUT;
    };
    host_string_new(host, text.as_ptr(), length, out)
}

/// Host-table `string_release` implementation shared by `bnc` and `bni`.
extern "C" fn host_string_release(_host: *mut c_void, text: *mut c_char) -> i32 {
    guarded(HOST_ERR_OTHER, || {
        if !text.is_null() {
            let _ = crate::string::bn_rt_str_release(text);
        }
        BN_OK
    })
}

#[cfg(test)]
#[path = "host_table_abi_tests.rs"]
mod tests;
