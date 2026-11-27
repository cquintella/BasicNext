// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ctrl-C in an interactive session stops the running work, not the program.

#![cfg(unix)]
#![allow(clippy::expect_used, reason = "integration test")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[test]
fn an_interrupt_sets_the_flag_and_the_process_goes_on() {
    let flag = Arc::new(AtomicBool::new(false));
    bn_os_process::cancel_on_interrupt(Arc::clone(&flag));
    let status = std::process::Command::new("kill")
        .arg("-INT")
        .arg(std::process::id().to_string())
        .status()
        .expect("run kill");
    assert!(status.success());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !flag.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(flag.load(Ordering::Acquire), "the interrupt set the flag");
}
