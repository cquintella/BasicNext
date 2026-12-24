// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The directories of the `host.libraries` table of the HOST configuration.

use std::path::{Path, PathBuf};

use crate::{ConfigErrorKind, FFI_PATHS, HostConfig, NATIVE_ROOTS};

/// The validated directories of the `host.libraries` table. Only [`resolve`]
/// fills one, so a directory it holds passed every check.
///
/// [`resolve`]: LibraryDirectories::resolve
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LibraryDirectories {
    native_roots: Vec<PathBuf>,
    ffi_paths: Vec<PathBuf>,
}

impl LibraryDirectories {
    /// No directory.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            native_roots: Vec::new(),
            ffi_paths: Vec::new(),
        }
    }

    /// Where native providers are loaded from.
    #[must_use]
    pub fn native_roots(&self) -> &[PathBuf] {
        &self.native_roots
    }

    /// Where the C libraries a program names are searched: never a source of
    /// providers.
    #[must_use]
    pub fn ffi_paths(&self) -> &[PathBuf] {
        &self.ffi_paths
    }

    /// Resolves the directories `config` names, relative ones from `base_dir`.
    ///
    /// # Errors
    ///
    /// The key whose directory is missing, is not a directory or is a link.
    pub fn resolve(base_dir: &Path, config: &HostConfig) -> Result<Self, ConfigErrorKind> {
        Ok(Self {
            native_roots: resolve_directories(base_dir, &config.native_roots, NATIVE_ROOTS)?,
            ffi_paths: resolve_directories(base_dir, &config.ffi_paths, FFI_PATHS)?,
        })
    }
}

fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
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

/// Resolves the directories of one `host.libraries` key; `key` names it in an
/// error.
fn resolve_directories(
    base_dir: &Path,
    raw_roots: &[String],
    key: &'static str,
) -> Result<Vec<PathBuf>, ConfigErrorKind> {
    let mut resolved = Vec::with_capacity(raw_roots.len());
    for entry in raw_roots {
        let raw_path = Path::new(entry);
        let candidate = if raw_path.is_relative() {
            let mut walked = base_dir.to_path_buf();
            for component in raw_path.components() {
                walked.push(component);
                if matches!(component, std::path::Component::Normal(_)) {
                    let meta = std::fs::symlink_metadata(&walked)
                        .map_err(|_| ConfigErrorKind::Field(key))?;
                    if is_symlink_or_reparse(&meta) || !meta.is_dir() {
                        return Err(ConfigErrorKind::Field(key));
                    }
                }
            }
            walked
        } else {
            raw_path.to_path_buf()
        };
        // Strip trailing path separators and `.` components so `symlink_metadata`
        // inspects the root entry itself rather than following it via `/` or `/.`.
        let normalized: PathBuf = candidate.components().collect();
        let meta =
            std::fs::symlink_metadata(&normalized).map_err(|_| ConfigErrorKind::Field(key))?;
        if is_symlink_or_reparse(&meta) || !meta.is_dir() {
            return Err(ConfigErrorKind::Field(key));
        }
        let canonical =
            std::fs::canonicalize(&normalized).map_err(|_| ConfigErrorKind::Field(key))?;
        resolved.push(canonical);
    }
    Ok(resolved)
}
