// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `scripts/check-change.sh` runs the tests in a temporary folder of their own
//! and fails when a passing test leaves something there.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use support::{TestDir, workspace_root};

const PACKAGE: &str = "bn_temporary_files_probe";
const LEFTOVER: &str = "bn-planted-leftover";

/// The output of check-change.sh for a package whose only test runs `body`.
fn check(label: &str, body: &str) -> Output {
    let directory = TestDir::new(label).expect("create the probe directory");
    let root = directory.join("probe");
    write(
        &root.join("Cargo.toml"),
        &format!(
            "[package]\nname = \"{PACKAGE}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
        ),
    );
    write(&root.join("src/lib.rs"), "//! A probe.\n");
    write(
        &root.join("tests/probe.rs"),
        &format!("//! A probe.\n\n#[test]\nfn probe() {{\n    {body}\n}}\n"),
    );
    write(&root.join(".gitignore"), "target\nCargo.lock\n");
    git(&root, &["init", "--quiet"]);
    git(&root, &["add", "--all"]);
    git(&root, &["commit", "--quiet", "--message", "base"]);
    Command::new("bash")
        .current_dir(&root)
        // An explicit PATH makes Windows find Git Bash before the WSL launcher.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env("TMPDIR", directory.path())
        .arg(workspace_root().join("scripts/check-change.sh"))
        .args(["--workspace", ".", "--package", PACKAGE])
        .output()
        .expect("run check-change.sh")
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent folder")).expect("create folder");
    fs::write(path, text).expect("write probe file");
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

#[test]
fn a_test_that_leaves_a_file_fails_the_check() {
    let output = check(
        "leftover-planted",
        &format!(
            "std::fs::write(std::env::temp_dir().join(\"{LEFTOVER}\"), \"\").expect(\"write\");"
        ),
    );
    let report = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(report.contains(LEFTOVER), "{report}");
    assert!(report.contains("1 passed, 0 failed"), "{report}");
}

#[test]
fn a_test_that_removes_its_file_passes_the_check() {
    let output = check(
        "leftover-removed",
        &format!(
            "let path = std::env::temp_dir().join(\"{LEFTOVER}-removed\");\n    \
             std::fs::write(&path, \"\").expect(\"write\");\n    \
             std::fs::remove_file(path).expect(\"remove\");"
        ),
    );
    let report = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(report.contains("1 passed, 0 failed"), "{report}");
}
