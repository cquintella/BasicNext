// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The log core links only against the shared leaves and the library ABI.
//! `bn_stdlib` stays one crate and may still depend on the runtime.

use std::fs;
use std::path::Path;

/// Crates the log core must not link.
const FORBIDDEN: &[&str] = &[
    "bn_rt",
    "bn_interp",
    "bn_ir",
    "bn_frontend",
    "bn_llvm",
    "bn_host_env",
];

/// Crates the log core may link. `bn_abi` is the one it may gain.
const ALLOWED: &[&str] = &["bn_catalog", "bn_core_text", "bn_types", "bn_abi"];

/// Names in the `[dependencies]` table. Build dependencies stay out of this set.
fn dependency_names(manifest: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut in_dependencies = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_dependencies = trimmed == "[dependencies]";
            continue;
        }
        if !in_dependencies || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, _)) = trimmed.split_once('=') {
            names.push(name.trim());
        }
    }
    names
}

#[test]
fn library_sdk_log_core_links_only_against_the_abi() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(root.join("libraries/bn_core_log/Cargo.toml"))
        .expect("bn_core_log manifest");
    for name in dependency_names(&manifest) {
        assert!(!FORBIDDEN.contains(&name), "bn_core_log depends on {name}");
        assert!(
            ALLOWED.contains(&name),
            "bn_core_log depends on {name}, outside the ABI set"
        );
    }

    let stdlib = fs::read_to_string(root.join("libraries/bn_stdlib/Cargo.toml"))
        .expect("bn_stdlib manifest");
    assert!(
        stdlib.contains("name = \"bn_stdlib\""),
        "bn_stdlib stays one crate"
    );
    assert!(
        dependency_names(&stdlib).contains(&"bn_rt"),
        "bn_stdlib may still depend on bn_rt"
    );

    let exports = root.join("libraries/bn_stdlib/src/log_abi");
    for entry in fs::read_dir(&exports).expect("log exports") {
        let path = entry.expect("log export entry").path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name == "abi_tests.rs" || path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let source = fs::read_to_string(&path).expect("log export source");
        assert!(
            !source.contains("bn_host_env")
                && !source.contains("bn_interp")
                && !source.contains("bn_llvm")
                && !source.contains("bn_frontend")
                && !source.contains("bn_ir::")
                && !source.contains("bn_rt::"),
            "{} calls the host outside bn_abi",
            path.display()
        );
    }
}
