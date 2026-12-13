//! Unit tests stay beside their owner in explicitly named test source files.

use std::{fs, path::Path};

/// Each violation by its path from `root`, with `/` separators on every host.
fn inspect(root: &Path, directory: &Path, violations: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("source directory") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            inspect(root, &path, violations);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let stem = path.file_stem().expect("Rust file name").to_string_lossy();
            if stem.ends_with("_tests") || stem == "test_support" {
                continue;
            }
            let source = fs::read_to_string(&path).expect("Rust source");
            if stem == "tests" || source.lines().any(|line| line.trim() == "#[test]") {
                let relative = path.strip_prefix(root).unwrap_or(&path);
                violations.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

#[test]
fn unit_tests_live_in_named_files_beside_their_modules() {
    let root = &crate::support::gate_root();
    let mut violations = Vec::new();
    for group in ["crates", "libraries"] {
        for entry in fs::read_dir(root.join(group)).expect("workspace group") {
            let source = entry.expect("crate entry").path().join("src");
            if source.is_dir() {
                inspect(root, &source, &mut violations);
            }
        }
    }
    violations.sort();
    assert!(
        violations.is_empty(),
        "gate rule TEST-LAYOUT: move unit tests to <module>_tests.rs and retain their cfg(test) module:\n{}",
        violations.join("\n")
    );
}
