// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `unsafe` code only where it is approved. The workspace denies
//! `unsafe_code`, so every use carries an `allow` or `expect` of that lint;
//! the gate finds those attributes in production sources and requires each
//! file to be listed in `tests/unsafe_locations.list`, which only shrinks.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const LIST: &str = "tests/unsafe_locations.list";
const SOURCE_ROOT: &str = "crates";
const LINT: &str = "unsafe_code";
const ATTRIBUTES: [&str; 2] = ["allow(", "expect("];

/// A test module kept beside its source, or a test directory: not production.
fn is_test_source(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    stem == "tests"
        || stem.ends_with("_tests")
        || path.components().any(|part| part.as_os_str() == "tests")
}

fn rust_sources(directory: &Path, found: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read {}: {error}", directory.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| panic!("read {}: {error}", directory.display()))
            .path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && !is_test_source(&path)
        {
            found.push(path);
        }
    }
}

/// Whether `source` allows or expects `unsafe_code` in any attribute, across
/// line breaks and lists (`#[allow(\n    unsafe_code,\n    reason = ...)]`).
fn allows_unsafe(source: &str) -> bool {
    let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
    ATTRIBUTES.iter().any(|attribute| {
        compact.match_indices(attribute).any(|(start, _)| {
            let rest = &compact[start + attribute.len()..];
            rest.split(')')
                .next()
                .is_some_and(|inside| inside.split(',').any(|item| item == LINT))
        })
    })
}

/// The listed paths, and the lines that list a path twice or name no
/// approved use (an entry is a path, a tab, then its use).
fn listed(root: &Path) -> (BTreeSet<String>, Vec<String>) {
    let text = fs::read_to_string(root.join(LIST)).expect("read the unsafe locations list");
    let mut paths = BTreeSet::new();
    let mut malformed = Vec::new();
    for line in text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
    {
        let (path, approved_use) = line.split_once('\t').unwrap_or((line, ""));
        if approved_use.trim().is_empty() || !paths.insert(path.trim().to_owned()) {
            malformed.push(line.to_owned());
        }
    }
    (paths, malformed)
}

#[test]
fn unsafe_code_lives_only_in_approved_files() {
    let root = &crate::support::gate_root();
    let mut sources = Vec::new();
    rust_sources(&root.join(SOURCE_ROOT), &mut sources);
    assert!(!sources.is_empty(), "the gate reads the workspace sources");
    let found: BTreeSet<String> = sources
        .iter()
        .filter(|path| {
            allows_unsafe(
                &fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("read {}: {error}", path.display())),
            )
        })
        .filter_map(|path| path.strip_prefix(root).ok())
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect();
    let (approved, malformed) = listed(root);
    let unapproved: Vec<_> = found.difference(&approved).collect();
    let stale: Vec<_> = approved.difference(&found).collect();
    assert!(
        unapproved.is_empty() && stale.is_empty() && malformed.is_empty(),
        "gate rule UNSAFE-LOCATIONS: unsafe code outside the approved files (add a reasoned line to {LIST} only after approval): {unapproved:?}\n\
         listed files that no longer allow unsafe code (remove them; the list only shrinks): {stale:?}\n\
         lines listing a path twice or naming no approved use: {malformed:?}"
    );
}

#[test]
fn the_detector_sees_multi_line_attributes_and_ignores_other_lints() {
    assert!(allows_unsafe(
        "#[allow(\n    unsafe_code,\n    reason = \"C ABI\"\n)]"
    ));
    assert!(allows_unsafe(
        "#![expect(clippy::cast_sign_loss, unsafe_code)]"
    ));
    assert!(!allows_unsafe("#[allow(clippy::unsafe_removed_from_name)]"));
    assert!(!allows_unsafe("let text = \"unsafe { }\";"));
}
