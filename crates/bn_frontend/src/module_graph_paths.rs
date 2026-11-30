// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where an import's module file is: the exact-name checks over the module
//! roots, with each directory listed once per graph.

use std::{fs, path::Path};

use super::Loader;

impl Loader<'_> {
    /// Whether `root` holds the module `parts` with every directory and the
    /// file named letter for letter (0.7.md, "Module names and files"), even on
    /// a file system that ignores case.
    pub(super) fn exact_module_exists(&mut self, root: &Path, parts: &[String]) -> bool {
        let Some((file, directories)) = parts.split_last() else {
            return false;
        };
        let mut directory = root.to_path_buf();
        for name in directories {
            if !self.has_exact_entry(&directory, name) {
                return false;
            }
            directory.push(name);
        }
        self.has_exact_entry(&directory, &format!("{file}.bn"))
    }

    /// Whether `directory` has an entry named `name` exactly; each directory
    /// is listed once per graph.
    pub(super) fn has_exact_entry(&mut self, directory: &Path, name: &str) -> bool {
        self.directories
            .entry(directory.to_path_buf())
            .or_insert_with(|| {
                fs::read_dir(directory)
                    .ok()
                    .map(|entries| entries.flatten().map(|entry| entry.file_name()).collect())
            })
            .as_ref()
            .is_some_and(|names| names.contains(std::ffi::OsStr::new(name)))
    }
}
