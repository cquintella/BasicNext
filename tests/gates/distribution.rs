//! Build scripts and CI may only request packages that the workspace provides.

use std::{collections::BTreeSet, fs, process::Command, time::Duration};

use super::support::run;

#[test]
fn distribution_builds_only_existing_workspace_packages() {
    let root = &crate::support::gate_root();
    let output = run(
        Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .current_dir(root)
            .args([
                "metadata",
                "--locked",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ]),
        None,
        Duration::from_secs(30),
    )
    .expect("workspace metadata");
    assert!(output.status.success(), "metadata: {output:?}");
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("metadata JSON");
    let packages: BTreeSet<&str> = metadata["packages"]
        .as_array()
        .expect("workspace packages")
        .iter()
        .map(|package| package["name"].as_str().expect("package name"))
        .collect();
    for file in [
        ".github/workflows/ci.yml",
        "scripts/install.sh",
        "scripts/install.ps1",
        "scripts/build-test-prereqs.sh",
    ] {
        let source = fs::read_to_string(root.join(file)).expect("distribution build source");
        for line in source.lines().filter(|line| line.contains("cargo build")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            for pair in words
                .windows(2)
                .filter(|pair| matches!(pair[0], "-p" | "--package"))
            {
                let package = pair[1].trim_end_matches(['"', ')', ';']);
                assert!(
                    packages.contains(package),
                    "gate rule DISTRIBUTION-PACKAGES: {file}: unavailable package {package}: {line}"
                );
            }
        }
    }
}
