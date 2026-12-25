// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A private identifier is found in every kind of text file, data files
//! included, and wherever it stands in the line: a citing word before it is not
//! needed. `gates::public_references` holds the other shapes.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use support::{TestDir, workspace_root};

const SCANNER: &str = "tests/check-public-references.sh";

/// The files of `root` with a finding.
fn files_with_findings(root: &Path) -> BTreeSet<String> {
    let output = Command::new("bash")
        // An explicit PATH makes Windows search it before System32, whose
        // `bash.exe` is the WSL launcher, not Git Bash.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(root)
        .arg(workspace_root().join(SCANNER))
        .arg("--root")
        .arg(root)
        .output()
        .expect("run the public-reference scanner");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.split('\t').next().unwrap_or_default().to_owned())
        .collect()
}

/// Built at run time, so this file holds no private identifier.
fn private_identifiers() -> [(&'static str, String); 3] {
    [
        ("issue", format!("B{}", 330)),
        ("decision", format!("DEC-{}", 55)),
        ("activity", format!("LSP-{}-{}", "BOUND", 1)),
    ]
}

#[test]
fn a_private_identifier_is_found_in_data_files_and_plain_comments() {
    let tree = TestDir::new("public-reference-files").expect("directory");
    let mut planted = BTreeSet::new();
    for (kind, identifier) in private_identifiers() {
        for (name, text) in [
            (
                format!("{kind}.csv"),
                format!("\"id\",\"Added for {identifier}\",false\n"),
            ),
            (
                format!("{kind}.json"),
                format!("{{ \"reason\": \"{identifier} regression\" }}\n"),
            ),
            (
                format!("{kind}.rs"),
                format!("    // 4. {identifier} regression: no warning.\n"),
            ),
        ] {
            std::fs::write(tree.join(&name), text).expect("plant the identifier");
            planted.insert(name);
        }
    }
    assert_eq!(files_with_findings(tree.path()), planted);
}

#[test]
fn a_public_name_of_a_similar_shape_passes() {
    let tree = TestDir::new("public-reference-names").expect("directory");
    // The first two would be findings of this file, so they are built at run time.
    for (name, text) in [
        (
            "digest.md",
            format!("HMAC-{}-256 and SHA-512 over UTF-8.\n", "SHA"),
        ),
        (
            "color.css",
            format!("a {{ color: #1B2B330F; background: #B{} }}\n", 33),
        ),
        (
            "advisory.json",
            "{ \"id\": \"RUSTSEC-2026-0459\" }\n".to_owned(),
        ),
        ("base64.txt", "xB330y AB330 B330x\n".to_owned()),
        ("date.csv", "\"DEC-2026\",\"ISO-8601-1\"\n".to_owned()),
    ] {
        std::fs::write(tree.join(name), text).expect("write the public text");
    }
    assert_eq!(files_with_findings(tree.path()), BTreeSet::new());
}

#[test]
fn the_tree_holds_no_private_identifier() {
    assert_eq!(files_with_findings(&workspace_root()), BTreeSet::new());
}
