// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The directory of a test, for the integration tests of the other packages,
//! which include this file by path.

use std::path::PathBuf;

#[path = "unique_directory.rs"]
mod unique_directory;

/// A directory under the system temporary folder that is removed, with its
/// content (`*.bnbuild.log` included), when the value drops, also when the
/// test fails.
pub(crate) struct TestDirectory(PathBuf);

impl TestDirectory {
    /// `label` becomes part of the name; a label with a space forces a server
    /// to decode the editor's file URI.
    pub(crate) fn new(label: &str) -> Self {
        Self(unique_directory::create(label).expect("create test directory"))
    }

    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0)
            && !std::thread::panicking()
        {
            panic!("remove test directory {}: {error}", self.0.display());
        }
    }
}
