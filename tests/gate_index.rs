//! The gate inventory matches the rules the repository actually runs.
//!
//! Discovery reads the gate entry points independently of the inventory:
//! the pre-tag block of `scripts/test-battery.sh`, the runner list of
//! `scripts/repository-gates.sh`, the modules of `tests/gates.rs`, every
//! shell script those reach by path, and the `#[test]` functions of the
//! gate targets. Both directions are compared; each finding names one rule ID.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[path = "support/gate_discovery.rs"]
mod gate_discovery;
#[allow(
    dead_code,
    reason = "the evidence types are read by tests/gate_cases.rs"
)]
#[path = "support/gate_inventory.rs"]
mod gate_inventory;

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use gate_discovery::{BATTERY, GATES_REGISTRY, GateDiscovery, InventoryCheck};
use gate_inventory::{EXCLUDED_INVOCATIONS, GATE_INVENTORY};
use support::{TestDir, workspace_root};

fn findings_in(root: &Path) -> io::Result<Vec<String>> {
    let found = GateDiscovery::new(root).run()?;
    Ok(InventoryCheck::new(GATE_INVENTORY, EXCLUDED_INVOCATIONS, &found).findings())
}

/// A disposable copy of every file discovery reads in the real tree.
fn copied_inputs(label: &str) -> TestDir {
    let root = workspace_root();
    let found = GateDiscovery::new(&root)
        .run()
        .expect("discover the real tree");
    let copy = TestDir::new(label).expect("create a temporary tree");
    for input in &found.inputs {
        let target: PathBuf = copy.join(input);
        fs::create_dir_all(target.parent().expect("input has a parent"))
            .expect("create input directory");
        fs::copy(root.join(input), &target).expect("copy input");
    }
    copy
}

fn edit(copy: &TestDir, relative: &str, change: impl FnOnce(String) -> String) -> String {
    let path = copy.join(relative);
    let original = fs::read_to_string(&path).expect("read copied input");
    fs::write(&path, change(original.clone())).expect("write changed input");
    original
}

fn assert_only(findings: &[String], id: &str) {
    assert!(
        findings.len() == 1 && findings[0].starts_with(&format!("{id}: ")),
        "expected one finding for {id}, got {findings:#?}"
    );
}

#[test]
fn the_real_tree_matches_the_inventory() {
    let findings = findings_in(&workspace_root()).expect("discover the real tree");
    assert!(
        findings.is_empty(),
        "gate inventory drift:\n{}",
        findings.join("\n")
    );
}

#[test]
fn an_unregistered_rule_in_an_existing_runner_fails_with_its_id() {
    let copy = copied_inputs("gate-index-unregistered");
    let script = "tests/check-shared-cores.sh";
    let original = edit(&copy, script, |text| {
        text.replacen(
            "\nexit \"$GATE_STATUS\"",
            "\ngate_reject SHARED-CORES-PLANTED \"planted\"\nexit \"$GATE_STATUS\"",
            1,
        )
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "SHARED-CORES-PLANTED",
    );
    fs::write(copy.join(script), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn a_removed_rule_with_a_surviving_row_fails_with_its_id() {
    let copy = copied_inputs("gate-index-removed");
    let script = "tests/check-shared-cores.sh";
    let original = edit(&copy, script, |text| {
        text.lines()
            .filter(|line| !line.contains("gate_reject SHARED-CORES-DISPATCH "))
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "SHARED-CORES-DISPATCH",
    );
    fs::write(copy.join(script), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn an_unregistered_rust_test_and_a_renamed_rule_test_each_fail_with_their_id() {
    let copy = copied_inputs("gate-index-rust");
    let file = "tests/gates/no_python.rs";
    let original = edit(&copy, file, |text| {
        text.replacen(
            "fn the_tree_has_no_python(",
            "fn the_tree_is_python_free(",
            1,
        )
    });
    let findings = findings_in(copy.path()).expect("discover the edited copy");
    assert_eq!(findings.len(), 2, "{findings:#?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.starts_with("NO-PYTHON: ")),
        "{findings:#?}"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.starts_with(&format!("{file}::the_tree_is_python_free: "))),
        "{findings:#?}"
    );
    fs::write(copy.join(file), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn an_unregistered_pre_tag_command_fails_with_the_command() {
    let copy = copied_inputs("gate-index-command");
    edit(&copy, BATTERY, |text| {
        text.replacen(
            "  cargo fmt --all --check",
            "  cargo doc --no-deps || exit 1\n  cargo fmt --all --check",
            1,
        )
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "cargo doc --no-deps",
    );
}

#[test]
fn a_missing_gate_input_is_a_discovery_failure_not_a_pass() {
    let copy = copied_inputs("gate-index-missing");
    fs::remove_file(copy.join("tests/check-value-layout.sh")).expect("remove an input");
    let error = findings_in(copy.path()).expect_err("a missing input must not pass");
    assert!(
        error.to_string().contains("tests/check-value-layout.sh"),
        "{error}"
    );
    fs::remove_file(copy.join(GATES_REGISTRY)).expect("remove the registry");
    let error = findings_in(copy.path()).expect_err("a missing registry must not pass");
    assert!(error.to_string().contains(GATES_REGISTRY), "{error}");
}

#[test]
#[ignore = "report: prints every row's invocation, for the execution profiles"]
fn report_invocations() {
    for row in GATE_INVENTORY {
        println!("{}\t{}", row.id, row.invocation);
    }
}
