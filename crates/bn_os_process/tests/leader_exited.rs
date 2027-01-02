// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A timeout after the child itself exited is still a timeout: the child is
//! kept unreaped until the call ends, and ending a group whose only member is
//! that ended child is not a termination failure.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use bn_host_exec::{Policy, TIMEOUT};
use bn_os_process::OsProcessControl;
use std::time::Duration;

#[test]
fn timeout_after_the_leader_exited_is_timeout() {
    let policy = Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_millis(300),
        capture_limit: 1024,
    };
    // `set -m` puts the background job in a group of its own; it keeps the
    // child's stdout open past the deadline while the child has exited.
    let failure = bn_host_exec::run(
        "/bin/sh",
        &["-c", "set -m; sleep 2 & exit 0"],
        &policy,
        &OsProcessControl,
    )
    .expect_err("the job holds stdout past the timeout");
    assert_eq!(failure.code, TIMEOUT, "{}", failure.message());
}
