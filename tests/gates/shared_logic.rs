// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Gate against code written twice across the crates of this workspace. A
//! rule lives once, in the crate that owns it (`bn_core_*`, `bn_host_*`,
//! `bn_types`, `bn_ir`, `bn_diag`, `bn_abi`, `bn_native_loader`, …); the
//! others call it. The signals, the owner of each shared concern and the
//! normalization are those of `bn_duplication_gate`, which the standard
//! libraries' gate uses too. `tests/shared_logic.allow` lists the accepted
//! findings, each with its reason; it only shrinks: a finding not listed
//! fails, and so does a listed one that no longer occurs.

use std::{fs, path::PathBuf};

/// Workspace folders whose `*/src` trees are production code.
const CRATE_ROOTS: &[&str] = &["crates", "libraries"];

fn root() -> PathBuf {
    crate::support::gate_root()
}

/// Library adapters live in `libraries/`, and no production crate depends on
/// gate tooling (a `*_gate` crate is a dev-dependency only).
fn assert_crate_placement() {
    for entry in fs::read_dir(root().join("crates")).expect("read crates") {
        let path = entry.expect("crate entry").path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        assert!(
            !name.starts_with("bn_lib_"),
            "gate rule SHARED-LOGIC: library adapter crate `crates/{name}` must reside in `libraries/`, not `crates/`"
        );
        let manifest = fs::read_to_string(path.join("Cargo.toml")).unwrap_or_default();
        let dependencies = manifest
            .split("\n[")
            .filter(|section| section.starts_with("dependencies]"))
            .collect::<String>();
        assert!(
            !dependencies.lines().any(|line| line
                .split('=')
                .next()
                .is_some_and(|key| key.trim().ends_with("_gate"))),
            "gate rule SHARED-LOGIC: crates/{name} depends on gate tooling outside [dev-dependencies]"
        );
    }
}

#[test]
fn no_code_is_written_twice_across_crates() {
    assert_crate_placement();
    let sources =
        bn_duplication_gate::crate_sources(&root(), "", CRATE_ROOTS).expect("read the crates");
    assert!(sources.len() > 200, "scan found too few files");
    let found = bn_duplication_gate::findings(&sources);
    let allow = fs::read_to_string(root().join("tests/shared_logic.allow"))
        .expect("read tests/shared_logic.allow (a missing list is not an empty one)");
    if let Err(report) = bn_duplication_gate::check_allow_list(&found, &allow) {
        panic!("gate rule SHARED-LOGIC: {report}");
    }
}
