// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one way a test helper creates its directory. The integration tests of
//! other packages include this file by path.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static UNIQUE_ID: AtomicU64 = AtomicU64::new(0);

/// Creates `{label}-{process}-{counter}` in the system temporary folder. A
/// directory that exists belongs to an ended run whose process number came
/// back: it is left alone and the next counter is tried.
pub(crate) fn create(label: &str) -> io::Result<PathBuf> {
    loop {
        let id = UNIQUE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{label}-{}-{id}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}
