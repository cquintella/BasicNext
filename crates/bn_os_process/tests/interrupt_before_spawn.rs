// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ctrl-C in an interactive session that arrives while no `HOST.Exec` child
//! is being started still stops the next start of the interrupted turn: no
//! spawn window opens until the session clears its cancel flag. Its own test
//! binary: the Unix test signals its own process.

#![allow(clippy::expect_used, reason = "integration test")]

#[cfg(unix)]
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::time::{Duration, Instant};

use bn_host_exec::ProcessControl as _;

/// How long the interrupt may take to reach the flag.
#[cfg(unix)]
const DEADLINE: Duration = Duration::from_secs(10);
#[cfg(unix)]
const POLL_INTERVAL: Duration = Duration::from_millis(10);

#[cfg(unix)]
#[test]
#[allow(unsafe_code, reason = "a signal disposition is set before the test")]
fn an_interrupt_before_a_spawn_window_refuses_the_start() {
    // A terminal session starts with the default disposition; a test run as
    // a background job inherits SIGINT ignored.
    // SAFETY: setting a disposition touches no memory of ours.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    let flag = Arc::new(AtomicBool::new(false));
    bn_os_process::cancel_on_interrupt(Arc::clone(&flag));
    let control = bn_os_process::OsProcessControl;

    let status = Command::new("kill")
        .arg("-INT")
        .arg(std::process::id().to_string())
        .status()
        .expect("run kill");
    assert!(status.success());
    let deadline = Instant::now() + DEADLINE;
    while !flag.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "the interrupt reached the handler"
        );
        std::thread::sleep(POLL_INTERVAL);
    }

    assert!(
        control.open_spawn_window().is_none(),
        "the interrupted turn starts no child"
    );
    // The session clears the flag when the turn ends; starts work again.
    flag.store(false, Ordering::Release);
    assert!(
        control.open_spawn_window().is_some(),
        "the next turn starts children"
    );
}

/// Windows: Ctrl-C only sets the session flag (the console delivers the
/// event to the children that exist); a raised console event needs a console
/// of its own, so the flag is set as the handler sets it.
#[cfg(windows)]
#[test]
fn an_interrupt_before_a_spawn_window_refuses_the_start() {
    let flag = Arc::new(AtomicBool::new(false));
    bn_os_process::cancel_on_interrupt(Arc::clone(&flag));
    let control = bn_os_process::OsProcessControl;
    assert!(control.open_spawn_window().is_some());
    flag.store(true, Ordering::Release);
    assert!(
        control.open_spawn_window().is_none(),
        "the interrupted turn starts no child"
    );
    flag.store(false, Ordering::Release);
    assert!(control.open_spawn_window().is_some());
}
