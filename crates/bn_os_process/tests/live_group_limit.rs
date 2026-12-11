// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every `HOST.Exec` child is named to the signal handlers that end it with
//! the program: past the handlers' capacity no child starts, so none can
//! outlive the program. Unix only (Windows contains children in job objects,
//! which have no such limit); its own test binary, as it fills the
//! process-wide capacity.

#![cfg(unix)]
#![allow(clippy::expect_used, reason = "integration test")]

use bn_host_exec::{ProcessControl as _, SpawnRefusal};

/// The live process groups the signal handlers can name (`LIVE_GROUPS_MAX`).
const CAPACITY: usize = 256;

/// Both tests fill the process-wide capacity, so they run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn past_the_live_group_capacity_no_child_starts() {
    let _serial = serial();
    let control = bn_os_process::OsProcessControl;
    let windows: Vec<_> = (0..CAPACITY)
        .map(|_| control.open_spawn_window().expect("within capacity"))
        .collect();
    assert!(
        matches!(control.open_spawn_window(), Err(SpawnRefusal::AtCapacity)),
        "a child past the capacity would be unreachable by a signal"
    );
    drop(windows);
    assert!(
        control.open_spawn_window().is_ok(),
        "capacity is given back"
    );
}

/// A child adopted with every slot taken is refused rather than left
/// unnamed to the handlers.
#[test]
fn adopting_with_no_free_slot_fails_closed() {
    use std::os::unix::process::CommandExt as _;
    let _serial = serial();
    let control = bn_os_process::OsProcessControl;
    let windows: Vec<_> = (0..CAPACITY)
        .map(|_| control.open_spawn_window().expect("within capacity"))
        .collect();
    let mut children = Vec::new();
    let mut trees = Vec::new();
    for _ in 0..CAPACITY {
        let child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("start sleep");
        trees.push(control.contain(&child).expect("a reserved slot"));
        children.push(child);
    }
    drop(windows);
    let mut extra = std::process::Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("start sleep");
    let refused = control.contain(&extra).is_err();
    extra.kill().expect("end the extra sleeper");
    extra.wait().expect("reap the extra sleeper");
    for (tree, mut child) in trees.into_iter().zip(children) {
        tree.kill().expect("end a sleeper");
        tree.release();
        child.wait().expect("reap a sleeper");
    }
    assert!(refused, "the extra child has no slot");
}
