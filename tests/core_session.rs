// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that empty and populated session benchmark sample slices compute
//! identical statistics through `bn_interpret_driver::summarize_samples` and
//! that the session calculation window exemption is removed from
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

use bn_interpret_driver::{SampleSummary, summarize_samples};
use support::workspace_root;

#[test]
fn summarize_samples_handles_empty_and_populated_slices() {
    assert_eq!(summarize_samples(&mut []), SampleSummary::default());

    assert_eq!(
        summarize_samples(&mut [42]),
        SampleSummary {
            total: 42,
            min: 42,
            median: 42,
            mean: 42,
        }
    );

    let mut odd = [30_u128, 10, 50, 20, 40];
    assert_eq!(
        summarize_samples(&mut odd),
        SampleSummary {
            total: 150,
            min: 10,
            median: 30,
            mean: 30,
        }
    );

    let mut even = [40_u128, 10, 30, 20];
    assert_eq!(
        summarize_samples(&mut even),
        SampleSummary {
            total: 100,
            min: 10,
            median: 30,
            mean: 25,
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
