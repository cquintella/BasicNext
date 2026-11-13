// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The language core does not know a library that left it. A library is
//! served through its module and binding descriptor; no source file of
//! `crates/` names it, its classes as `Value` variants, its native symbols,
//! or its crates. Tests of the core are outside this rule: they may load a
//! library to exercise the generic path.

use std::fs;
use std::path::{Path, PathBuf};

/// The core crates.
const CORE: &str = "crates";

/// Each library the core no longer knows, with the words that would name it.
const LIBRARIES: &[(&str, &[&str])] = &[(
    "BNLog",
    &[
        "BNLog",
        "bnlog",
        "LogLogger",
        "LogFields",
        "LogEntry",
        "bn_rt_log_",
        "log_abi",
        "bn_core_log",
        "bn_lib_log",
        "lib-log",
    ],
)];

/// Production sources: `.rs` files outside test files and test folders,
/// and every `Cargo.toml`.
fn production_files(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "target" {
                production_files(&path, found);
            }
        } else if name == "Cargo.toml"
            || (path.extension().is_some_and(|extension| extension == "rs")
                && !name.ends_with("tests.rs"))
        {
            found.push(path);
        }
    }
}

#[test]
fn the_core_names_no_library_that_left_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    production_files(&root.join(CORE), &mut files);
    files.sort();
    let mut problems = Vec::new();
    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            for (library, words) in LIBRARIES {
                if let Some(word) = words.iter().find(|word| line.contains(**word)) {
                    let shown = file.strip_prefix(root).unwrap_or(file).display();
                    problems.push(format!(
                        "{shown}:{}: names {library} (`{word}`)",
                        number + 1
                    ));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{} line(s) of the core name a library that left it:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// The data the core ships (`share/bn/`).
const CORE_DATA: &str = "share/bn";

/// Every file under `directory`.
fn data_files(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            data_files(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// A library that left the core takes its data with it: no catalog,
/// diagnostic or other file the core ships is named for it.
#[test]
fn the_core_ships_no_data_of_a_library_that_left_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    data_files(&root.join(CORE_DATA), &mut files);
    files.sort();
    let problems = files
        .iter()
        .filter_map(|file| {
            let name = file.file_name()?.to_string_lossy().into_owned();
            let (library, word) = LIBRARIES.iter().find_map(|(library, words)| {
                words
                    .iter()
                    .find(|word| name.contains(**word))
                    .map(|word| (library, word))
            })?;
            let shown = file.strip_prefix(root).unwrap_or(file).display();
            Some(format!("{shown}: belongs to {library} (`{word}`)"))
        })
        .collect::<Vec<_>>();
    assert!(
        problems.is_empty(),
        "{} file(s) of the core belong to a library that left it:\n{}",
        problems.len(),
        problems.join("\n")
    );
}
