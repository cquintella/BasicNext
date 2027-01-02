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

/// Every `<name> <version>` that a registry serves to `lock`.
fn registry_packages(lock: &str) -> BTreeSet<String> {
    let value = |block: &str, field: &str| {
        block
            .lines()
            .find_map(|line| line.strip_prefix(field)?.strip_prefix(" = \""))
            .map(|rest| rest.trim_end_matches('"').to_owned())
    };
    lock.split("[[package]]")
        .filter(|block| block.contains("\nsource = \"registry+"))
        .filter_map(|block| {
            Some(format!(
                "{} {}",
                value(block, "name")?,
                value(block, "version")?
            ))
        })
        .collect()
}

/// The installers and the release carry the license texts of the packages
/// compiled into the programs; an update of `Cargo.lock` updates the file.
#[test]
fn distribution_carries_the_license_of_every_locked_package() {
    let root = &crate::support::gate_root();
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("read Cargo.lock");
    assert!(
        !lock
            .lines()
            .any(|line| line.starts_with("source = ") && !line.starts_with("source = \"registry+")),
        "gate rule DISTRIBUTION-LICENSES: a package of a source that is no registry"
    );
    let locked = registry_packages(&lock);
    assert!(locked.len() > 50, "the scan of Cargo.lock found too few");
    let texts = fs::read_to_string(root.join("share/bn/licenses/rust-crates.txt"))
        .expect("read the license texts");
    // The names of the packages stand between a line of `=` and a line of `-`.
    let listed: BTreeSet<String> = texts
        .split(&format!("\n{}\n", "=".repeat(80)))
        .skip(1)
        .filter_map(|section| section.split_once(&format!("\n{}\n", "-".repeat(80))))
        .flat_map(|(names, _)| names.lines())
        .filter_map(|line| line.strip_prefix("* "))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        listed, locked,
        "gate rule DISTRIBUTION-LICENSES: run scripts/third-party-licenses.sh --kept licenses \
         Cargo.lock share/bn/licenses/rust-crates.txt"
    );
    // The standard library is inside every program too, and no Cargo.lock names it.
    let library = fs::read_to_string(root.join("share/bn/licenses/rust-library.txt"))
        .expect("read the license texts of the standard library");
    let pin = fs::read_to_string(root.join("rust-toolchain.toml")).expect("read the toolchain");
    let channel = pin
        .lines()
        .find_map(|line| line.strip_prefix("channel = "))
        .expect("the channel")
        .trim_matches('"');
    let first = library.lines().next().unwrap_or_default();
    assert!(
        first.starts_with(&format!("The standard library of Rust {channel}")),
        "gate rule DISTRIBUTION-LICENSES: run scripts/third-party-licenses.sh --rust-library \
         share/bn/licenses/rust-library.txt: it begins with {first:?}, the toolchain is {channel}"
    );
    for text in [
        "The Rust Project Developers",
        "Apache License",
        "hashbrown-",
    ] {
        assert!(
            library.contains(text),
            "gate rule DISTRIBUTION-LICENSES: no {text:?} in the library"
        );
    }
}
