// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that empty, populated, and saturated benchmark duration slices
//! compute identical statistics through `bn_interpret_driver::summarize_durations`
//! and that the session calculation window exemption is removed from
//! `tests/shared_logic.allow`.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::time::Duration;

use bn_interpret_driver::{DurationSummary, summarize_durations};
use support::workspace_root;

#[test]
fn summarize_durations_handles_empty_populated_and_saturating_slices() {
    assert_eq!(summarize_durations(&mut []), DurationSummary::default());

    assert_eq!(
        summarize_durations(&mut [Duration::from_micros(42)]),
        DurationSummary {
            total: Duration::from_micros(42),
            min: Duration::from_micros(42),
            median: Duration::from_micros(42),
            mean: Duration::from_micros(42),
        }
    );

    let mut odd = [
        Duration::from_nanos(30),
        Duration::from_nanos(10),
        Duration::from_nanos(50),
        Duration::from_nanos(20),
        Duration::from_nanos(40),
    ];
    assert_eq!(
        summarize_durations(&mut odd),
        DurationSummary {
            total: Duration::from_nanos(150),
            min: Duration::from_nanos(10),
            median: Duration::from_nanos(30),
            mean: Duration::from_nanos(30),
        }
    );

    // Even length yields upper-middle element (`samples[len / 2]`).
    let mut even = [
        Duration::from_nanos(40),
        Duration::from_nanos(10),
        Duration::from_nanos(30),
        Duration::from_nanos(20),
    ];
    assert_eq!(
        summarize_durations(&mut even),
        DurationSummary {
            total: Duration::from_nanos(100),
            min: Duration::from_nanos(10),
            median: Duration::from_nanos(30),
            mean: Duration::from_nanos(25),
        }
    );

    let mut saturated = [Duration::MAX, Duration::from_secs(1)];
    assert_eq!(
        summarize_durations(&mut saturated),
        DurationSummary {
            total: Duration::MAX,
            min: Duration::from_secs(1),
            median: Duration::MAX,
            mean: Duration::MAX / 2,
        }
    );
}

#[test]
fn shared_logic_allowlist_has_no_session_window() {
    let allowlist = fs::read_to_string(workspace_root().join("tests/shared_logic.allow"))
        .expect("read shared_logic.allow");
    assert!(
        !allowlist.contains("session_server.rs|crates/bnr/src/session.rs"),
        "session calculation duplicate window still listed in shared_logic.allow"
    );
}
