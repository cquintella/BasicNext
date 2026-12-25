// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The frontend boundary holds for every workspace member, not for a list of
//! the members someone remembered: the name of the frontend is refused in each
//! member outside `FRONTEND_USERS`, and what a compiled program or the
//! interpreter core links never reaches the frontend through another crate.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/dependency_rules.rs"]
mod dependency_rules;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_bench.rs"]
mod gate_bench;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_discovery.rs"]
mod gate_discovery;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_inventory.rs"]
mod gate_inventory;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_runner.rs"]
mod gate_runner;

use std::collections::BTreeSet;

use gate_bench::{Owner, Step, Workbench, member_steps};
use gate_runner::{Rejection, Verdict};

const CHECKER: Owner = Owner::Script("scripts/check-forbidden-deps.sh");
const TREE_CHECKER: Owner = Owner::InTree("tests/check-forbidden-deps.sh");
const NAMED: &str = "DEPS-BACKEND-FRONTEND";
const REACHED: &str = "DEPS-RUNTIME-FRONTEND";
const EDGE: &str = "use bn_frontend::ast::Program;\n";
const DEPENDENCIES: &str = "[dependencies]\n";

/// The members that work on the source of a program.
const FRONTEND_USERS: [&str; 7] = [
    "crates/bn_cli",
    "crates/bn_dap",
    "crates/bn_frontend",
    "crates/bn_interpret_driver",
    "crates/bn_lsp",
    "crates/bn_thunk_build",
    "crates/bnr",
];

/// What a compiled program or the interpreter core links.
const RUNTIME_MEMBERS: [(&str, &str); 4] = [
    ("bn_rt", "crates/bn_rt/Cargo.toml"),
    ("bn_interp", "crates/bn_interp/Cargo.toml"),
    ("bn_llvm", "crates/bn_llvm/Cargo.toml"),
    ("bn_distribution", "libraries/bn_distribution/Cargo.toml"),
];

fn members() -> BTreeSet<String> {
    let manifest = std::fs::read_to_string(support::workspace_root().join("Cargo.toml"))
        .expect("read the workspace manifest");
    manifest
        .lines()
        .find_map(|line| line.strip_prefix("members = ["))
        .expect("the members line")
        .trim_end_matches(']')
        .split(',')
        .map(|name| name.trim().trim_matches('"').to_owned())
        .collect()
}

fn rejections(verdict: Verdict, rule: &str) -> Vec<Rejection> {
    match verdict {
        Verdict::Rejected(rejections) => rejections
            .into_iter()
            .filter(|rejection| rejection.rule == rule)
            .collect(),
        Verdict::Clean => Vec::new(),
        failure @ Verdict::CheckerFailure { .. } => panic!("the checker failed: {failure:?}"),
    }
}

#[test]
fn every_member_outside_the_frontend_users_is_refused_its_name() {
    let members = members();
    let users: BTreeSet<String> = FRONTEND_USERS.map(str::to_owned).into();
    assert!(
        users.is_subset(&members),
        "a frontend user left the workspace"
    );
    let steps: Vec<Step> = members
        .iter()
        .map(|member| {
            let probe: &'static str = format!("{member}/src/gate_probe.rs").leak();
            Step::Write(probe, EDGE)
        })
        .collect();
    let found = rejections(Workbench::new().with(CHECKER, &steps), NAMED);
    let refused: BTreeSet<String> = members
        .iter()
        .filter(|member| {
            let probe = format!("{member}/src/gate_probe.rs");
            found
                .iter()
                .any(|rejection| rejection.message.contains(&probe))
        })
        .cloned()
        .collect();
    assert_eq!(refused, &members - &users);
}

#[test]
fn no_runtime_member_reaches_the_frontend_through_another_crate() {
    let mut bench = Workbench::new();
    for (package, manifest) in RUNTIME_MEMBERS {
        let mut steps = member_steps("crates/bn_gate_probe", "src/lib.rs", "pub fn probe() {}\n");
        steps.push(Step::Append(
            "crates/bn_gate_probe/Cargo.toml",
            "\n[dependencies]\nbn_frontend = { path = \"../bn_frontend\" }\n",
        ));
        let edge = if manifest.starts_with("crates/") {
            "[dependencies]\nbn_gate_probe = { path = \"../bn_gate_probe\" }\n"
        } else {
            "[dependencies]\nbn_gate_probe = { path = \"../../crates/bn_gate_probe\" }\n"
        };
        steps.push(Step::Replace(manifest, DEPENDENCIES, edge));
        steps.push(Step::RefreshLock);
        let found = rejections(bench.with(TREE_CHECKER, &steps), REACHED);
        assert!(
            found
                .iter()
                .any(|rejection| rejection.message.starts_with(&format!("{package} "))),
            "{package}: {found:?}"
        );
    }
}
