// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Dependency gate:
//! `bnc` (the native compiler executable) and the default runtime archive
//! (`bn_rt`) have no dependency on a BN* library stack or an async web
//! runtime, and no BN* library crate sits in `crates/`. The rules live in
//! `support/dependency_rules.rs`, shared with their C1–C6 cases.

use crate::{dependency_rules::DependencyRules, support::workspace_root};

#[test]
fn bnc_executable_does_not_depend_on_web_runtimes() {
    let rejections = DependencyRules::new(&workspace_root())
        .bnc()
        .expect("read the bnc dependency tree");
    assert!(rejections.is_empty(), "AC9 violation: {rejections:#?}");
}

#[test]
fn default_runtime_archive_does_not_depend_on_web_runtimes() {
    let rejections = DependencyRules::new(&workspace_root())
        .runtime()
        .expect("read the bn_rt dependency tree");
    assert!(rejections.is_empty(), "AC9 violation: {rejections:#?}");
}
