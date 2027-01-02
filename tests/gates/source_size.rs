// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Source-size ratchet. A source file stays at or below 1000 lines (skill
//! `rust-low-level-development`); the files already above it are capped at
//! their size when the gate was added and may only shrink.

use std::{fs, path::Path};

const MAX_LINES: usize = 1000;

/// The folders whose crates are measured (`<group>/<crate>/src`).
const SCAN_GROUPS: [&str; 2] = ["crates", "libraries"];

/// Files over `MAX_LINES` when the gate was added, with their size then.
/// Lower a ceiling when its file shrinks; drop the entry once it fits.
const CEILINGS: &[(&str, usize)] = &[
    ("crates/bn_ir/src/validate.rs", 1024),
    ("crates/bn_llvm/src/lib.rs", 1065),
];

fn rust_sources(directory: &Path, files: &mut Vec<String>) {
    let mut entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("directory entry").path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_sources(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn line_count(path: &Path) -> usize {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .lines()
        .count()
}

/// The `src` folder of every crate under `group` (`crates`, `libraries`).
fn group_sources(root: &Path, group: &str, files: &mut Vec<String>) {
    let directory = root.join(group);
    let mut crates = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("crate entry").path())
        .collect::<Vec<_>>();
    crates.sort();
    for crate_dir in crates {
        let source = crate_dir.join("src");
        if source.is_dir() {
            rust_sources(&source, files);
        }
    }
}

/// Every source file the gate measures: the workspace `src`, and the `src`
/// of each crate of each group.
fn scanned_sources(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    // Every scanned folder exists in the tree; a missing one is an input the
    // gate cannot read (`rust_sources` panics), not a folder within budget.
    rust_sources(&root.join("src"), &mut files);
    for group in SCAN_GROUPS {
        group_sources(root, group, &mut files);
    }
    files
}

/// The files of `root` above their limit, as `path: N lines (limit M)`.
fn violations(root: &Path, ceilings: &[(&str, usize)]) -> Vec<String> {
    let prefix = format!("{}/", root.to_string_lossy().replace('\\', "/"));
    scanned_sources(root)
        .iter()
        .filter_map(|file| {
            let relative = file.strip_prefix(&prefix).unwrap_or(file);
            let lines = line_count(Path::new(file));
            let limit = ceilings
                .iter()
                .find(|(path, _)| *path == relative)
                .map_or(MAX_LINES, |(_, ceiling)| *ceiling);
            (lines > limit).then(|| format!("{relative}: {lines} lines (limit {limit})"))
        })
        .collect()
}

#[test]
fn source_files_stay_within_their_line_budget() {
    let root = &crate::support::gate_root();
    // The scan reads every crate first, so a tree it cannot read fails as an
    // input error before any ceiling is judged stale.
    let found = violations(root, CEILINGS);
    for (path, _) in CEILINGS {
        assert!(
            root.join(path).is_file(),
            "gate rule SOURCE-SIZE: {path} is listed in CEILINGS but does not exist; drop the entry"
        );
    }
    assert!(
        found.is_empty(),
        "gate rule SOURCE-SIZE: split these files by function and domain:\n{}",
        found.join("\n")
    );
}

/// A file one line over the limit is reported wherever its crate lives: in
/// `libraries/` as in `crates/`.
#[test]
fn a_planted_long_file_fails_in_every_group() {
    let root = std::env::temp_dir().join(format!("bn-source-size-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    // A tree has every scanned folder: the workspace `src` and each group.
    fs::create_dir_all(root.join("src")).expect("create the workspace src");
    let long = "// line\n".repeat(MAX_LINES + 1);
    for group in SCAN_GROUPS {
        let source = root.join(group).join("planted").join("src");
        fs::create_dir_all(&source).expect("create planted crate");
        fs::write(source.join("long.rs"), &long).expect("write planted file");
        fs::write(source.join("short.rs"), "// line\n").expect("write short file");
    }
    let found = violations(&root, &[]);
    fs::remove_dir_all(&root).expect("remove planted tree");
    let expected = SCAN_GROUPS
        .iter()
        .map(|group| {
            format!(
                "{group}/planted/src/long.rs: {} lines (limit {MAX_LINES})",
                MAX_LINES + 1
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found, expected,
        "one violation per group, and only the long file"
    );
}

/// Words that name no domain: a file called by one collects unrelated code.
const NAMES_WITHOUT_DOMAIN: [&str; 6] = ["helper", "helpers", "util", "utils", "misc", "common"];

/// The files of `root` whose name, or folder below `src`, has such a word.
fn files_without_domain(root: &Path) -> Vec<String> {
    let prefix = format!("{}/", root.to_string_lossy().replace('\\', "/"));
    scanned_sources(root)
        .iter()
        .map(|file| file.strip_prefix(&prefix).unwrap_or(file).to_owned())
        .filter(|file| {
            let (_, below) = file.split_once("src/").unwrap_or(("", file));
            below
                .trim_end_matches(".rs")
                .split(['/', '_'])
                .any(|word| NAMES_WITHOUT_DOMAIN.contains(&word))
        })
        .collect()
}

#[test]
fn no_helpers_filenames() {
    let found = files_without_domain(&crate::support::gate_root());
    assert!(
        found.is_empty(),
        "gate rule FILE-NAMES: name these files by the domain of their code:\n{}",
        found.join("\n")
    );
}
