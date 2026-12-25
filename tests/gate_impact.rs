//! Changed-package selection: `scripts/check-change.sh` tests every package a
//! change can break, not only the packages whose files changed. A change to
//! one workspace crate selects its transitive dependents, a dependent added
//! later included, and the root package, whose integration tests exercise
//! the crates together; a dependency graph that cannot be read fails the run
//! instead of selecting nothing.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[allow(dead_code, reason = "shared gate support")]
#[path = "support/gate_runner.rs"]
mod gate_runner;

use gate_runner::IsolatedTree;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const SCRIPT: &str = "scripts/check-change.sh";
const ROOT_PACKAGE: &str = "bn";
const CHANGED: &str = "bn_rt";
const CHANGED_SOURCE: &str = "crates/bn_rt/src/lib.rs";
/// A direct dependent of `bn_rt` in the tracked manifests.
const DEPENDENT: &str = "bn_interp";
/// Reached from `bn_interp`, so only a transitive walk selects it.
const TRANSITIVE: &str = "bni";
/// Depends on no workspace crate: a `bn_rt` change cannot break it.
const UNRELATED: &str = "bn_source";
const PROBE: &str = "bn_gate_impact_probe";

/// A copy of the tracked tree as its own repository, every file committed.
fn committed_tree(label: &str) -> IsolatedTree {
    let tree = IsolatedTree::from_tracked(label, &["."]).expect("copy the tracked tree");
    git(tree.root(), &["init", "--quiet"]);
    git(tree.root(), &["add", "--all"]);
    git(tree.root(), &["commit", "--quiet", "--message", "base"]);
    tree
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=gate", "-c", "user.email=gate@invalid"])
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

/// Appends a comment to the changed crate's root, uncommitted.
fn change_the_runtime(root: &Path) {
    let path = root.join(CHANGED_SOURCE);
    let mut text = fs::read_to_string(&path).expect("read the runtime root");
    text.push_str("// A change to the runtime only.\n");
    fs::write(&path, text).expect("write the runtime root");
}

/// The selection `check-change.sh --list-packages` prints for `root`.
fn selection(root: &Path, path: Option<&str>) -> Output {
    let mut command = Command::new("bash");
    command
        .current_dir(root)
        .arg(SCRIPT)
        .args(["--workspace", "."])
        .arg("--list-packages");
    // The log folder of the script goes with the tree.
    command.env("TMPDIR", root.join("target"));
    command.env(
        "PATH",
        path.map_or_else(
            || std::env::var_os("PATH").unwrap_or_default(),
            std::ffi::OsString::from,
        ),
    );
    command.output().expect("run check-change.sh")
}

fn packages(output: &Output) -> Vec<String> {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_runtime_only_change_selects_the_root_package_and_every_dependent() {
    let tree = committed_tree("gate-impact-runtime");
    change_the_runtime(tree.root());
    let selected = packages(&selection(tree.root(), None));
    for wanted in [CHANGED, ROOT_PACKAGE, DEPENDENT, TRANSITIVE] {
        assert!(
            selected.iter().any(|name| name == wanted),
            "{wanted} is not selected: {selected:?}"
        );
    }
    assert!(
        !selected.iter().any(|name| name == UNRELATED),
        "a package the change cannot reach is selected: {selected:?}"
    );
}

#[test]
fn a_dependent_added_later_is_selected() {
    let tree = committed_tree("gate-impact-member");
    let root = tree.root();
    let member = root.join("crates").join(PROBE);
    fs::create_dir_all(member.join("src")).expect("create the probe member");
    fs::write(
        member.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{PROBE}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = \
             false\n\n[dependencies]\n{CHANGED} = {{ path = \"../{CHANGED}\" }}\n"
        ),
    )
    .expect("write the probe manifest");
    fs::write(member.join("src/lib.rs"), "//! A gate probe.\n").expect("write the probe source");
    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).expect("read the workspace manifest");
    let registered = text.replacen(
        "members = [",
        &format!("members = [\"crates/{PROBE}\", "),
        1,
    );
    assert_ne!(registered, text, "the workspace lists its members");
    fs::write(&manifest, registered).expect("register the probe member");
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "--message", "probe"]);
    change_the_runtime(root);
    let selected = packages(&selection(root, None));
    assert!(
        selected.iter().any(|name| name == PROBE),
        "the new dependent is not selected: {selected:?}"
    );
}

#[test]
fn an_unreadable_dependency_graph_fails_the_run() {
    let tree = committed_tree("gate-impact-graph");
    change_the_runtime(tree.root());
    // A `cargo` that cannot answer, first on PATH.
    let shim = tree.root().join("gate-impact-shim");
    fs::create_dir_all(&shim).expect("create the shim folder");
    fs::write(shim.join("cargo"), "#!/bin/sh\nexit 101\n").expect("write the cargo shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(shim.join("cargo"), fs::Permissions::from_mode(0o755))
            .expect("make the shim executable");
    }
    let mut path = std::ffi::OsString::from(&shim);
    path.push(if cfg!(windows) { ";" } else { ":" });
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let output = selection(tree.root(), path.to_str());
    assert_eq!(
        output.status.code(),
        Some(1),
        "an unreadable graph is a failed run: {output:?}"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).trim().is_empty(),
        "no selection is printed from an unreadable graph: {output:?}"
    );
}
