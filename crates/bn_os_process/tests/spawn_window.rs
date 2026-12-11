// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A signal that arrives after a `HOST.Exec` child is started but before its
//! group is named to the signal handlers still ends that child: the spawn
//! window holds the signal back and acts on it once the group is contained.
//! Unix only; its own test binary, as it signals its own process.

#![cfg(unix)]
#![allow(clippy::expect_used, reason = "integration test")]

use std::os::unix::process::CommandExt as _;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bn_host_exec::ProcessControl as _;

/// How long the interrupt may take to reach the flag or end the child.
const DEADLINE: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Waits until `done` holds or the deadline passes; returns whether it held.
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    true
}

#[test]
#[allow(unsafe_code, reason = "a signal disposition is set before the test")]
fn an_interrupt_between_spawn_and_contain_ends_the_new_child() {
    // A terminal session starts with the default disposition; a test run as
    // a background job inherits SIGINT ignored.
    // SAFETY: setting a disposition touches no memory of ours.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    let flag = Arc::new(AtomicBool::new(false));
    bn_os_process::cancel_on_interrupt(Arc::clone(&flag));
    let control = bn_os_process::OsProcessControl;

    let window = control
        .open_spawn_window()
        .expect("no signal is ending the program");
    let mut child = Command::new("/bin/sleep")
        .arg("50")
        .process_group(0)
        .spawn()
        .expect("start sleep");
    let status = Command::new("kill")
        .arg("-INT")
        .arg(std::process::id().to_string())
        .status()
        .expect("run kill");
    assert!(status.success());
    assert!(
        wait_until(|| flag.load(Ordering::Acquire)),
        "the interrupt reached the handler"
    );
    let tree = control.contain(&child).expect("contain");
    drop(window);

    let ended = wait_until(|| tree.exited(&mut child).unwrap_or(false));
    if !ended {
        // Leave no 50-second sleeper behind a failed assertion.
        child.kill().expect("end the sleeper");
    }
    tree.release();
    child.wait().expect("reap the child");
    assert!(
        ended,
        "the held interrupt ended the child started in the window"
    );
}
