// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The files native libraries hold open through the host table
//! (value-memory-abi.md, "Library host files"): one table per program, each
//! file owned by the library that opened it. `P` is what a host keeps with a
//! private file until it is published or discarded.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The file slot a failed open leaves; `0` is never a file handle.
pub const NO_FILE: u64 = 0;
/// The first file handle a table gives out.
const FIRST_FILE: u64 = 1;

/// The files a host opened for libraries, by handle. Each file sits behind
/// its own lock: a write holds that file only, never the table, so a slow
/// write does not stall the other files.
#[derive(Debug)]
pub struct HostFiles<P> {
    next: u64,
    files: HashMap<u64, OpenFile<P>>,
    /// Places held for files being opened: counted against the bound so two
    /// concurrent opens cannot both pass it.
    reserved: Arc<AtomicUsize>,
}

/// The most library files a program holds open at once, all libraries
/// together (value-memory-abi.md).
pub const MAX_OPEN_LIBRARY_FILES: usize = 256;

/// A file of the table and the library that opened it.
#[derive(Debug)]
pub struct OpenFile<P> {
    owner: Box<[u8]>,
    file: Arc<Mutex<Option<File>>>,
    private: Option<(PathBuf, P)>,
}

impl<P> OpenFile<P> {
    /// The open file, once: the entry no longer holds it.
    pub fn take_file(&self) -> Option<File> {
        self.file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// The path and staged output of a private file, once: whoever takes them
    /// publishes or discards the file.
    pub fn take_private(&mut self) -> Option<(PathBuf, P)> {
        self.private.take()
    }
}

impl<P> Drop for OpenFile<P> {
    fn drop(&mut self) {
        drop(self.take_file());
    }
}

/// A place for a file being opened, held for one library. Its drop gives the
/// place back, so an open that fails or panics loses none.
#[derive(Debug)]
pub struct Reservation {
    owner: Box<[u8]>,
    reserved: Arc<AtomicUsize>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.reserved.fetch_sub(1, Ordering::AcqRel);
    }
}

impl<P> Default for HostFiles<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P> HostFiles<P> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            next: FIRST_FILE,
            files: HashMap::new(),
            reserved: Arc::default(),
        }
    }

    /// Closes every file of the table.
    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// Holds a place for one more file of `owner`, before it is opened.
    ///
    /// # Errors
    ///
    /// `owner` names no library, or the program already holds
    /// [`MAX_OPEN_LIBRARY_FILES`] (open or being opened).
    pub fn reserve(&self, owner: &[u8]) -> io::Result<Reservation> {
        if owner.is_empty() {
            return Err(crate::kind::denied(bn_catalog::text(
                "file",
                "library.no_owner.message",
            )));
        }
        // Raised under the table's lock, which every caller holds; the drop
        // of a reservation lowers it without that lock.
        let held = self
            .files
            .len()
            .saturating_add(self.reserved.load(Ordering::Acquire));
        if held >= MAX_OPEN_LIBRARY_FILES {
            return Err(io::Error::other(bn_catalog::text(
                "file",
                "library.open_files_bound.message",
            )));
        }
        self.reserved.fetch_add(1, Ordering::AcqRel);
        Ok(Reservation {
            owner: owner.into(),
            reserved: Arc::clone(&self.reserved),
        })
    }

    /// Keeps `file` in the place `reservation` held, for the library it was
    /// held for, and gives its handle. `private` is what publishes or discards
    /// a private file.
    ///
    /// # Errors
    ///
    /// The table has no handle left.
    pub fn insert(
        &mut self,
        reservation: Reservation,
        file: File,
        private: Option<(PathBuf, P)>,
    ) -> io::Result<u64> {
        let handle = self.next;
        let Some(next) = handle.checked_add(1) else {
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        };
        self.next = next;
        let open = OpenFile {
            owner: reservation.owner.clone(),
            file: Arc::new(Mutex::new(Some(file))),
            private,
        };
        drop(self.files.insert(handle, open));
        drop(reservation);
        Ok(handle)
    }

    /// The entry of `handle`, when `owner` opened it. A caller that names no
    /// library owns nothing.
    fn entry_for(&self, owner: &[u8], handle: u64) -> Option<&OpenFile<P>> {
        self.files
            .get(&handle)
            .filter(|open| !owner.is_empty() && *open.owner == *owner)
    }

    /// The file behind `handle`, when `owner` opened it: another library's
    /// handle is unknown to the caller.
    #[must_use]
    pub fn get_for(&self, owner: &[u8], handle: u64) -> Option<Arc<Mutex<Option<File>>>> {
        self.entry_for(owner, handle)
            .map(|open| Arc::clone(&open.file))
    }

    /// Takes `handle` out of the table when `owner` created it with
    /// `file_create_private`, giving back the staged output; any other handle is
    /// left as it is.
    pub fn discard_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile<P>> {
        self.entry_for(owner, handle)?.private.as_ref()?;
        self.files.remove(&handle)
    }

    /// Closes `handle` when `owner` opened it.
    pub fn remove_for(&mut self, owner: &[u8], handle: u64) -> Option<OpenFile<P>> {
        self.entry_for(owner, handle)?;
        self.files.remove(&handle)
    }

    /// How many files are open.
    #[must_use]
    pub fn open_count(&self) -> usize {
        self.files.len()
    }
}

#[cfg(test)]
#[path = "library_files_tests.rs"]
mod tests;
