// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every code of the diagnostic registry has a place that emits it and a test.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use support::workspace_root;

const REGISTRY: &str = "crates/bn_diag/src/lib.rs";
const REGISTRY_START: &str = "\ndiagnostic_registry! {\n";
/// The registry's own tests name codes without a program that gives them.
const REGISTRY_TESTS: &str = "crates/bn_diag/src/lib_tests.rs";
/// Records of the tree: they name every code and prove nothing.
const RECORDS: [&str; 3] = [
    "crates/bn_diag/tests/registry-golden.tsv",
    "tests/migration-ledger.csv",
    "tests/text_literals.list",
];

/// An entry of the registry: the name of its `DiagId` and the code it shows.
struct Entry {
    name: String,
    code: String,
}

/// The list of the registry, and the source without it.
fn split_registry(source: &str) -> (&str, String) {
    let (before, list) = source
        .split_once(REGISTRY_START)
        .expect("the registry list");
    let (list, after) = list.split_once("\n}").expect("the end of the list");
    (list, format!("{before}\n{after}"))
}

fn entries(list: &str) -> Vec<Entry> {
    list.lines()
        .filter_map(|line| line.trim().split_once(" { "))
        .map(|(name, fields)| Entry {
            name: name.to_owned(),
            code: fields
                .strip_prefix("code: \"")
                .and_then(|rest| rest.split_once('"'))
                .map_or(name, |(code, _)| code)
                .to_owned(),
        })
        .collect()
}

fn is_part(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn identifiers(text: &str) -> BTreeSet<&str> {
    text.split(|character| !is_part(character)).collect()
}

/// The names that `text` reads from `DiagId`.
fn handles(text: &str) -> BTreeSet<&str> {
    let uses = text.split("DiagId::").skip(1);
    uses.filter_map(|rest| rest.split(|character| !is_part(character)).next())
        .collect()
}

/// The source without its comment lines.
fn code_of(source: &str) -> String {
    let lines = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"));
    lines.collect::<Vec<_>>().join("\n")
}

fn files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("read a directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// The product's sources and the tests, each as one text.
fn corpora() -> (String, String) {
    let root = workspace_root();
    let mut found = Vec::new();
    files(&root.join("crates"), &mut found);
    files(&root.join("tests"), &mut found);
    let (mut product, mut tests) = (String::new(), String::new());
    for path in found {
        let name = path.strip_prefix(&root).expect("a path of the tree");
        let name = name.to_string_lossy().replace('\\', "/");
        if name == REGISTRY_TESTS || RECORDS.contains(&name.as_str()) {
            continue;
        }
        // A file that is not text names no code.
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let is_test =
            name.starts_with("tests/") || name.contains("/tests/") || name.ends_with("tests.rs");
        if is_test {
            tests.push_str(&text);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let text = if name == REGISTRY {
                split_registry(&text).1
            } else {
                text
            };
            product.push_str(&code_of(&text));
            product.push('\n');
        }
    }
    (product, tests)
}

/// The codes of `entries` that no line of `product` emits, and those no test
/// names.
fn gaps(entries: &[Entry], product: &str, tests: &str) -> (Vec<String>, Vec<String>) {
    let (handles, identifiers) = (handles(product), identifiers(tests));
    let codes = |missing: &dyn Fn(&Entry) -> bool| {
        let missing = entries.iter().filter(|entry| missing(entry));
        missing.map(|entry| entry.code.clone()).collect()
    };
    let emitted = |entry: &Entry| {
        handles.contains(entry.name.as_str()) || product.contains(&format!("\"{}\"", entry.code))
    };
    let tested = |entry: &Entry| {
        identifiers.contains(entry.code.as_str()) || identifiers.contains(entry.name.as_str())
    };
    (
        codes(&|entry| !emitted(entry)),
        codes(&|entry| !tested(entry)),
    )
}

#[test]
fn every_registered_code_is_emitted_and_tested() {
    let registry = fs::read_to_string(workspace_root().join(REGISTRY)).expect("the registry");
    let entries = entries(split_registry(&registry).0);
    assert!(entries.len() > 50, "only {} codes were read", entries.len());
    let (product, tests) = corpora();
    let (silent, untested) = gaps(&entries, &product, &tests);
    assert!(
        silent.is_empty() && untested.is_empty(),
        "no code emits {silent:?}; no test names {untested:?}"
    );
}

#[test]
fn a_code_with_no_use_is_found() {
    let registry = format!(
        "{REGISTRY_START}    USED {{ fluent: \"used\", severity: Error }},\n    \
         NUMBERED {{ code: \"E9001\", fluent: \"n\", severity: Error }},\n    \
         USED_NOWHERE {{ fluent: \"none\", severity: Error }},\n}}\n"
    );
    let entries = entries(split_registry(&registry).0);
    let product = code_of("report(DiagId::USED);\n// DiagId::USED_NOWHERE\nfail(\"E9001\");");
    let (silent, untested) = gaps(&entries, &product, "expects USED_NOWHERE and E9001");
    assert_eq!(silent, ["USED_NOWHERE"]);
    assert_eq!(untested, ["USED"]);
}
