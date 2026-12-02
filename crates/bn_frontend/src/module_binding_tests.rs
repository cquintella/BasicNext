// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The descriptor loader against entries that are not plain files.

use super::{bounded_text, check_typed_members, not_a_file, read_descriptor};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

/// How long a refusal may take; an open that waits for a FIFO writer never
/// answers.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

fn scratch(name: &str) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("bn-module-binding-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("scratch directory");
    directory
}

/// A link to nothing is a descriptor that exists and cannot be read, not a
/// library without one.
#[test]
fn a_dangling_link_is_a_refused_descriptor() {
    let directory = scratch("dangling");
    let module = directory.join("Lib.bn");
    std::os::unix::fs::symlink(directory.join("missing"), directory.join("Lib.binding"))
        .expect("symlink");
    let result = read_descriptor(&module);
    assert!(result.is_err(), "{result:?}");
    let _ = std::fs::remove_dir_all(&directory);
}

/// The open itself never waits: a FIFO that replaced the file after the
/// path check is refused at once.
#[test]
fn reading_a_fifo_answers_at_once() {
    let directory = scratch("fifo");
    let fifo = directory.join("Lib.binding");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
    let (sender, receiver) = mpsc::channel();
    let path = fifo.clone();
    std::thread::spawn(move || {
        let _ = sender.send(bounded_text(&path));
    });
    let answer = receiver
        .recv_timeout(ANSWER_WITHIN)
        .expect("the read answered");
    assert_eq!(answer, Err(not_a_file()));
    let _ = std::fs::remove_dir_all(&directory);
}

fn typed_table() -> bn_ir::binding::BindingTable {
    bn_ir::binding::BindingTable::parse(
        "binding\t2\narchive\tbn_math\nnative\tABS_INT64\tbn_math_abs_int64\tstatic\ti64\ti64\n",
    )
    .expect("descriptor")
}

/// A typed member serves a public member the module declares.
#[test]
fn a_typed_member_with_its_public_form_is_accepted() {
    assert_eq!(
        check_typed_members(&typed_table(), |name| name == "ABS"),
        Ok(())
    );
}

/// A typed member whose public form the module does not declare is refused,
/// naming both.
#[test]
fn a_typed_member_without_its_public_form_is_refused() {
    let detail = check_typed_members(&typed_table(), |_| false).expect_err("refused");
    assert!(
        detail.contains("ABS_INT64") && detail.contains("`ABS`"),
        "{detail}"
    );
}
