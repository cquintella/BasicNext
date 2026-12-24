// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The files native libraries hold open through the host table
//! (value-memory-abi.md, "Library host files"): one table per program, each
//! file owned by the library that opened it.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// The file slot a failed open leaves; `0` is never a file handle.
pub(crate) const NO_FILE: u64 = 0;
/// The first file handle a table gives out.
const FIRST_FILE: u64 = 1;

/// The files a host opened for libraries, by handle. Each file sits behind
/// its own lock: a write holds that file only, never the table, so a slow
/// write does not stall the other files.
#[derive(Debug)]
pub struct HostFiles {
    pub(crate) next: u64,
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
pub(crate) struct OpenFile {
    pub(crate) owner: Box<[u8]>,
    pub(crate) file: Arc<Mutex<Option<File>>>,
    pub(crate) private: Option<(PathBuf, crate::secure_fs::PrivateOutput)>,
}

impl OpenFile {
    pub(crate) fn take_file(&self) -> Option<File> {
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
    pub(crate) fn discard_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile> {
        let open = self.files.get(&handle)?;
        if *open.owner != *owner || open.private.is_none() {
            return None;
        }
        self.files.remove(&handle)
    }

    /// Closes `handle` when `owner` opened it.
    pub(crate) fn remove_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile> {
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
    pub(crate) fn remove(&mut self, handle: u64) -> bool {
        self.remove_for(&[], handle).is_some()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.files.len()
    }
}
