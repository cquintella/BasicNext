// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Pure-safe filesystem metadata bounds and refusal helpers shared by
//! [`crate::os`] and top-level provider resolution.

use std::fs::{File, Metadata};
use std::io::Read as _;
use std::path::Path;

use crate::LoadRefusal;

pub(crate) const MAX_SHARED_OBJECT_BYTES: u64 = 128 * 1024 * 1024;

/// Verified file bytes and OS handles pinned across the shared-object load.
pub(crate) struct PreparedFile {
    pub(crate) bytes: Vec<u8>,
    pub(crate) _held: Vec<File>,
}

impl PreparedFile {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

pub(crate) fn is_symlink_or_reparse(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) fn unsafe_perm(archive: &str, path: &Path) -> LoadRefusal {
    LoadRefusal::UnsafePermissions {
        archive: archive.to_owned(),
        path: path.to_owned(),
    }
}

pub(crate) fn not_regular(archive: &str, path: &Path) -> LoadRefusal {
    LoadRefusal::NotRegularFile {
        archive: archive.to_owned(),
        path: path.to_owned(),
    }
}

pub(crate) fn open_failed(archive: &str, path: &Path, error: &std::io::Error) -> LoadRefusal {
    LoadRefusal::OpenFailed {
        archive: archive.to_owned(),
        path: path.to_owned(),
        detail: error.to_string(),
    }
}

pub(crate) fn symlink_refusal(archive: &str, path: &Path) -> LoadRefusal {
    LoadRefusal::Symlink {
        archive: archive.to_owned(),
        path: path.to_owned(),
    }
}

pub(crate) fn read_bounded(
    file: &mut File,
    archive: &str,
    path: &Path,
) -> Result<Vec<u8>, LoadRefusal> {
    let mut bytes = Vec::new();
    file.take(MAX_SHARED_OBJECT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| LoadRefusal::OpenFailed {
            archive: archive.to_owned(),
            path: path.to_owned(),
            detail: error.to_string(),
        })?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_SHARED_OBJECT_BYTES {
        return Err(LoadRefusal::OpenFailed {
            archive: archive.to_owned(),
            path: path.to_owned(),
            detail: format!("{MAX_SHARED_OBJECT_BYTES}"),
        });
    }
    Ok(bytes)
}
