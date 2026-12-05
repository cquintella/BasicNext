// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Helpers the `bni` integration-test binaries share.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static UNIQUE_ID: AtomicU64 = AtomicU64::new(0);

/// A directory under the system temporary folder that is removed, with its
/// content (`*.bnbuild.log` included), when the value drops, also when the
/// test fails.
pub struct TestDirectory(PathBuf);

impl TestDirectory {
    /// `label` becomes part of the name; a label with a space forces a server
    /// to decode the editor's file URI.
    pub fn new(label: &str) -> Self {
        let id = UNIQUE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{label}-{}-{id}", std::process::id()));
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0)
            && !std::thread::panicking()
        {
            panic!("remove test directory {}: {error}", self.0.display());
        }
    }
}
