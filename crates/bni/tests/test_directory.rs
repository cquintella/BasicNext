// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The directory of a test, when an ended run left one of the same name.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests and test helpers"
)]

mod common;

use std::fs;

use common::TestDirectory;

const LEFTOVERS: u64 = 8;

/// A system reuses process numbers, so the names of a run that was killed come
/// back. This is the only test of the binary: its counter starts at zero.
#[test]
fn a_directory_left_by_a_run_of_the_same_process_number_is_not_used() {
    let label = "bni-leftover";
    let leftovers: Vec<_> = (0..LEFTOVERS)
        .map(|id| std::env::temp_dir().join(format!("{label}-{}-{id}", std::process::id())))
        .collect();
    for leftover in &leftovers {
        fs::create_dir_all(leftover).expect("create leftover directory");
        fs::write(leftover.join("old"), "old").expect("write leftover file");
    }

    let created = std::panic::catch_unwind(|| TestDirectory::new(label));
    let is_empty = created
        .as_ref()
        .is_ok_and(|directory| !directory.join("old").exists());
    drop(created);
    let kept = leftovers
        .iter()
        .all(|leftover| leftover.join("old").exists());
    for leftover in &leftovers {
        fs::remove_dir_all(leftover).expect("remove leftover directory");
    }

    assert!(is_empty, "a new, empty directory");
    assert!(kept, "the leftovers of the other run are untouched");
}
