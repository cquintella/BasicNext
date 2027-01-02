// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Entry operations of `HOST.FileSystem` on Unix:
//! the kind of an entry, an owner-only create of a directory or a file, a
//! read open, the removal of an empty directory, a rename and a change of
//! directory, none of which follows a final symbolic link. Each acts through
//! the descriptor of the parent directory, reached by the rooted walk under
//! a policy root or by a plain open without one, so a link swapped in after
//! a check is never written through.

#![cfg(unix)]
#![allow(unsafe_code)] // Narrow libc boundary for descriptor-relative entry calls.

use std::ffi::{CStr, CString, OsStr};
use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use crate::kind::{EntryKind, denied};

/// The modes of an owner-only directory and file. `fchmod` sets them again
/// after the create, so the process umask neither widens nor narrows them.
const PRIVATE_DIRECTORY_MODE: libc::mode_t = 0o700;
const PRIVATE_FILE_MODE: libc::mode_t = 0o600;
/// Group and other permission bits: owner-only means none is set.
const SHARED_PERMISSION_BITS: u32 = 0o077;
const SHARED_WRITE_BITS: u32 = 0o022;
const STICKY_DIRECTORY: u32 = 0o1000;

fn c_name(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

fn open_directory_at(parent: &File, name: &CStr) -> io::Result<File> {
    // SAFETY: the parent descriptor is live and name is a NUL-terminated single component.
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful openat returned a new owned descriptor.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
}

/// Where an entry operation acts: the parent directory and the final name,
/// or a directory with no name to act on (a policy root, `/`).
#[derive(Debug)]
pub struct Anchor {
    directory: File,
    name: Option<CString>,
}

impl Anchor {
    /// Pins a private staging directory in a parent where other users
    /// cannot rename entries belonging to this process.
    ///
    /// # Errors
    /// A shared parent without sticky protection, or a directory I/O error.
    pub fn create_stage(&self, entry: &OsStr) -> io::Result<Self> {
        let parent = self.directory.metadata()?;
        // SAFETY: geteuid takes no arguments and returns the effective user ID.
        let user = unsafe { libc::geteuid() };
        if (parent.uid() != user && parent.uid() != 0)
            || (parent.mode() & SHARED_WRITE_BITS != 0 && parent.mode() & STICKY_DIRECTORY == 0)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let entry = c_name(entry)?;
        self.create_private_directory()?;
        let result = self.name().and_then(|name| self.open_final_directory(name));
        match result {
            Ok(directory) => Ok(Self::named(directory, entry)),
            Err(error) => {
                let _ = self.remove_empty_directory();
                Err(error)
            }
        }
    }

    /// Creates an entry that can be read and written before publication.
    ///
    /// # Errors
    /// The entry is occupied or the filesystem refuses creation.
    pub fn create_stage_file(&self) -> io::Result<File> {
        self.create_private_file_with_access(libc::O_RDWR)
    }

    /// Checks that the staged entry still names `owned`, the open file it was
    /// created as. The system removes and links by name only; the staging
    /// directory is owner-only, so no other user can change the entry between
    /// this check and the use of the name.
    fn check_stage_file(&self, owned: &File) -> io::Result<()> {
        // Opens the entry itself, never through a link, so both identities come
        // from open files.
        let named = self.open_read()?.metadata()?;
        let owned = owned.metadata()?;
        if named.dev() == owned.dev() && named.ino() == owned.ino() {
            Ok(())
        } else {
            Err(denied(bn_catalog::text("file", "entry.stage_changed")))
        }
    }

    /// Publishes the staged entry only if it is still `owned` and the
    /// destination is vacant.
    ///
    /// # Errors
    /// The staged entry is another file, the destination is occupied or the filesystem refuses the link.
    pub fn publish_stage(&self, owned: &File, target: &Self) -> io::Result<()> {
        self.check_stage_file(owned)?;
        let source = self.name()?;
        let destination = target.name()?;
        // SAFETY: both directories are pinned, the names are single
        // NUL-terminated components, and no final link is followed.
        let result = unsafe {
            libc::linkat(
                self.directory.as_raw_fd(),
                source.as_ptr(),
                target.directory.as_raw_fd(),
                destination.as_ptr(),
                0,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Atomically publishes the staged entry, if it is still `owned`, over an existing regular file (or
    /// into a vacant destination), refusing symbolic links and directories.
    ///
    /// # Errors
    /// The staged entry is another file, the destination is a symbolic link or
    /// directory, or the filesystem refuses the rename.
    pub fn publish_stage_replace(&self, owned: &File, target: &Self) -> io::Result<()> {
        self.check_stage_file(owned)?;
        match target.kind() {
            Ok(crate::EntryKind::File) => {}
            Ok(crate::EntryKind::Directory) => {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            Ok(crate::EntryKind::Symlink | crate::EntryKind::Other) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    bn_catalog::text("file", "entry.replace_not_regular"),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let source = self.name()?;
        let destination = target.name()?;
        // SAFETY: both directories are pinned, the names are single
        // NUL-terminated components, and `renameat` never follows a final link.
        let result = unsafe {
            libc::renameat(
                self.directory.as_raw_fd(),
                source.as_ptr(),
                target.directory.as_raw_fd(),
                destination.as_ptr(),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Checks that both anchors still identify the same destination.
    ///
    /// # Errors
    /// The filesystem refuses metadata access.
    pub fn same_target(&self, other: &Self) -> io::Result<bool> {
        let first = self.directory.metadata()?;
        let second = other.directory.metadata()?;
        Ok(self.name == other.name && first.dev() == second.dev() && first.ino() == second.ino())
    }

    /// Removes the private staging entry in its pinned directory, if it is
    /// still `owned`.
    ///
    /// # Errors
    /// The entry is another file, which stays, or the filesystem refuses
    /// removal.
    pub fn remove_stage_file(&self, owned: &File) -> io::Result<()> {
        self.check_stage_file(owned)?;
        self.unlink(self.name()?, 0)
    }

    /// Removes the empty staging directory only if its name still refers
    /// to the directory held by this staged entry.
    ///
    /// # Errors
    /// The staging directory changed, is not empty, or the filesystem
    /// refuses removal.
    pub fn remove_stage_directory(&self, name: &Self) -> io::Result<()> {
        let current = name.open_final_directory(name.name()?)?.metadata()?;
        let pinned = self.directory.metadata()?;
        if current.dev() != pinned.dev() || current.ino() != pinned.ino() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // The parent was checked to prevent other users from replacing
        // this owned entry in create_stage.
        name.remove_empty_directory()
    }

    /// Returns an anchor for another single component in the pinned directory.
    ///
    /// # Errors
    /// Invalid component names or a failure to duplicate the directory descriptor.
    pub fn sibling(&self, name: &std::ffi::OsStr) -> io::Result<Self> {
        if Path::new(name).file_name() != Some(name) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = CString::new(name.as_bytes())?;
        Ok(Self::named(self.directory.try_clone()?, name))
    }

    /// Creates an anchor for a directory without a target name (a policy root).
    #[must_use]
    pub const fn root(directory: File) -> Self {
        Self {
            directory,
            name: None,
        }
    }

    /// Creates an anchor inside `directory` for entry `name`.
    #[must_use]
    pub const fn named(directory: File, name: CString) -> Self {
        Self {
            directory,
            name: Some(name),
        }
    }

    /// The final name; the anchored directory itself is not a write target.
    fn name(&self) -> io::Result<&CStr> {
        self.name
            .as_deref()
            .ok_or_else(|| denied(bn_catalog::text("file", "entry.root_not_target")))
    }

    /// What the entry is, without following a final symbolic link.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing entry; the system error otherwise.
    pub fn kind(&self) -> io::Result<EntryKind> {
        let Some(name) = &self.name else {
            return Ok(EntryKind::Directory);
        };
        let mut status = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: the parent descriptor is live, `name` is a NUL-terminated
        // single component, and `status` points to writable storage of the
        // size `fstatat` fills.
        let result = unsafe {
            libc::fstatat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                status.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fstatat` returned 0, so it initialized `status`.
        let mode = unsafe { status.assume_init() }.st_mode;
        Ok(match mode & libc::S_IFMT {
            libc::S_IFREG => EntryKind::File,
            libc::S_IFDIR => EntryKind::Directory,
            libc::S_IFLNK => EntryKind::Symlink,
            _ => EntryKind::Other,
        })
    }

    /// Creates the directory, owner-only (`0700`). A directory that keeps a
    /// group or other bit after `fchmod` is removed and the call fails.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` for an existing entry (a symbolic link included),
    /// `NotFound` for a missing parent, `PermissionDenied` when the result is
    /// not owner-only, and the system error otherwise.
    pub fn create_private_directory(&self) -> io::Result<()> {
        let Some(name) = &self.name else {
            return Err(io::ErrorKind::AlreadyExists.into());
        };
        // SAFETY: the parent descriptor is live and `name` is a NUL-terminated
        // single component; `mkdirat` never follows a final symbolic link.
        let result = unsafe {
            libc::mkdirat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                PRIVATE_DIRECTORY_MODE,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        let created = open_directory_at(&self.directory, name)
            .and_then(|directory| make_private(&directory, PRIVATE_DIRECTORY_MODE));
        if created.is_err() {
            let _ = self.unlink(name, libc::AT_REMOVEDIR);
        }
        created
    }

    /// Creates the file, owner-only (`0600`), and returns it open for
    /// writing. An existing entry is never truncated or followed.
    ///
    /// # Errors
    ///
    /// As [`Self::create_private_directory`].
    pub fn create_private_file(&self) -> io::Result<File> {
        self.create_private_file_with_access(libc::O_WRONLY)
    }

    fn create_private_file_with_access(&self, access: libc::c_int) -> io::Result<File> {
        let Some(name) = &self.name else {
            return Err(io::ErrorKind::AlreadyExists.into());
        };
        let flags = access | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: the parent descriptor is live, `name` is a NUL-terminated
        // single component, and the mode argument is supplied for O_CREAT.
        let descriptor = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                flags,
                libc::c_uint::from(PRIVATE_FILE_MODE),
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a successful `openat` returned a new owned descriptor.
        let file = File::from(unsafe { OwnedFd::from_raw_fd(descriptor) });
        if let Err(error) = make_private(&file, PRIVATE_FILE_MODE) {
            drop(file);
            let _ = self.unlink(name, 0);
            return Err(error);
        }
        Ok(file)
    }

    /// Opens the entry for reading without following a final symbolic link.
    /// The anchored directory itself opens as that directory. `O_NONBLOCK` keeps
    /// a FIFO swapped in after a check from blocking the open; it changes
    /// nothing for a regular file.
    ///
    /// # Errors
    ///
    /// The system error: `ELOOP` for a symbolic link, `NotFound` for a
    /// missing entry.
    pub fn open_read(&self) -> io::Result<File> {
        let Some(name) = &self.name else {
            return self.directory.try_clone();
        };
        // SAFETY: the parent descriptor is live and `name` is a NUL-terminated
        // single component; O_NOFOLLOW refuses a final symbolic link.
        let descriptor = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a successful `openat` returned a new owned descriptor.
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
    }

    /// Opens an existing regular lock file for read/write without following links.
    ///
    /// # Errors
    /// A non-file entry, a missing entry, or the system error.
    pub fn open_lock_file(&self) -> io::Result<File> {
        let name = self.name()?;
        // SAFETY: the directory descriptor is live and the name is a single
        // NUL-terminated component. Links are refused and FIFOs cannot block.
        let descriptor = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDWR | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful openat returned a new owned descriptor.
        let file = File::from(unsafe { OwnedFd::from_raw_fd(descriptor) });
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(file)
    }

    /// Removes a temporary entry from the pinned directory.
    pub fn remove_temporary_file(&self) {
        if let Some(name) = &self.name {
            let _ = self.unlink(name, 0);
        }
    }

    /// Removes the empty directory. A symbolic link or a file is not removed.
    ///
    /// # Errors
    ///
    /// `NotADirectory`, `DirectoryNotEmpty`, `NotFound`, a refusal for the
    /// anchored directory itself, and the system error otherwise.
    pub fn remove_empty_directory(&self) -> io::Result<()> {
        let name = self.name()?;
        // SAFETY: the parent descriptor is live and `name` is a NUL-terminated
        // single component; AT_REMOVEDIR removes only a directory and fails
        // with ENOTDIR on a symbolic link.
        let result = unsafe {
            libc::unlinkat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Renames the entry to `target`, replacing a regular file there. A
    /// directory or a symbolic link at `target` is not replaced. A link that
    /// takes the place of the checked file is replaced as an entry, never
    /// written through.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` for a directory or a symbolic link at `target`, a
    /// refusal for an anchored directory itself, `CrossesDevices` across file
    /// systems, and the system error otherwise.
    pub fn rename_to(&self, target: &Self) -> io::Result<()> {
        let source = self.name()?;
        let destination = target.name()?;
        match target.kind() {
            Ok(EntryKind::File) => {}
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // SAFETY: both parent descriptors are live and both names are
        // NUL-terminated single components; `renameat` moves the entry
        // itself and never follows a symbolic link.
        let result = unsafe {
            libc::renameat(
                self.directory.as_raw_fd(),
                source.as_ptr(),
                target.directory.as_raw_fd(),
                destination.as_ptr(),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Makes the entry the working directory of the process with `fchdir`,
    /// never through a symbolic link.
    ///
    /// # Errors
    ///
    /// `NotADirectory` for a file or a symbolic link, `NotFound` for a
    /// missing entry, and the system error otherwise.
    pub fn change_directory(&self) -> io::Result<()> {
        let directory = match &self.name {
            None => self.directory.try_clone()?,
            Some(name) => self.open_final_directory(name)?,
        };
        // SAFETY: `directory` owns a live directory descriptor for the call.
        let result = unsafe { libc::fchdir(directory.as_raw_fd()) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Opens the final directory without following a symbolic link. A link is
    /// not a directory here: Linux reports `ELOOP` and macOS `ENOTDIR`
    /// for it, and both become `ENOTDIR`.
    fn open_final_directory(&self, name: &CStr) -> io::Result<File> {
        // SAFETY: the parent descriptor is live and `name` is a NUL-terminated
        // single component.
        let descriptor = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if descriptor < 0 {
            let error = io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(libc::ELOOP) {
                io::Error::from_raw_os_error(libc::ENOTDIR)
            } else {
                error
            });
        }
        // SAFETY: a successful `openat` returned a new owned descriptor.
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
    }

    /// Removes the entry just created after a failed owner-only check. The
    /// result is ignored: the create already failed, and that is reported.
    fn unlink(&self, name: &CStr, flags: libc::c_int) -> io::Result<()> {
        // SAFETY: the parent descriptor is live and `name` is a NUL-terminated
        // single component; `unlinkat` never follows a final symbolic link.
        let result = unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), flags) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// The anchor of `path` without a policy root: the parent is opened as the
/// system resolves it, and only the final component is never followed.
///
/// # Errors
///
/// Returns an error if the parent directory cannot be opened.
pub fn anchor_unrooted(path: &Path) -> io::Result<Anchor> {
    let absolute = std::path::absolute(path)?;
    match (absolute.parent(), absolute.file_name()) {
        (Some(parent), Some(name)) => Ok(Anchor {
            directory: open_directory(parent)?,
            name: Some(c_name(name)?),
        }),
        _ => Ok(Anchor {
            directory: open_directory(&absolute)?,
            name: None,
        }),
    }
}

fn open_directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
}

/// Whether the group of `model` can write it.
fn group_writes(model: &Metadata) -> bool {
    model.mode() & 0o020 != 0
}

/// Gives `file`, which replaces `model`, its group when the group can write
/// `model`: a new file has another group otherwise, which would then write it.
///
/// # Errors
///
/// The system refuses the group.
pub fn keep_shared_group(file: &File, model: &Metadata) -> io::Result<()> {
    if group_writes(model) && file.metadata()?.gid() != model.gid() {
        std::os::unix::fs::fchown(file, None, Some(model.gid()))?;
    }
    Ok(())
}

/// Makes the lock file of `model` as open as `model` is: with its group and mode
/// when its group can write it, and private otherwise.
///
/// # Errors
///
/// The lock belongs to another user, or the system refuses the group.
pub fn share_lock_like(lock: &File, model: &Metadata) -> io::Result<()> {
    // A lock is empty and has one name; anything else is another file of this user
    // under the name of the lock, which stays as private as it is.
    let found = lock.metadata()?;
    if found.nlink() != 1 || found.len() != 0 {
        return Ok(());
    }
    keep_shared_group(lock, model)?;
    let mode = if group_writes(model) {
        model.mode() & 0o666
    } else {
        u32::from(PRIVATE_FILE_MODE)
    };
    lock.set_permissions(Permissions::from_mode(mode))
}

/// Sets `mode` on the open entry and checks that no group or other bit is
/// left (the mode bits are the check; inherited ACLs are not read).
#[allow(clippy::useless_conversion)]
fn make_private(entry: &File, mode: libc::mode_t) -> io::Result<()> {
    entry.set_permissions(Permissions::from_mode(u32::from(mode)))?;
    let mode = entry.metadata()?.permissions().mode();
    if is_private(mode) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            bn_catalog::text("file", "entry.not_private"),
        ))
    }
}

/// Whether `mode` grants nothing to the group or to others.
#[must_use]
pub const fn is_private(mode: u32) -> bool {
    mode & SHARED_PERMISSION_BITS == 0
}

#[cfg(test)]
#[path = "secure_tests.rs"]
mod tests;
