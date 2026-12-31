// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Each version of the language stands alone: no document of `language/<v>/`
//! cites a file of another version (0.7.md, "Status").

use std::{fs, path::Path};

const LANGUAGE: &str = "language";
const DOCUMENTS: [&str; 2] = [".md", ".ebnf"];
const TREES: [&str; 2] = ["language/", "../"];

/// The `<major>.<minor>` of a run of digits and dots that is a version.
fn line_of(run: &str) -> Option<String> {
    let parts: Vec<&str> = run.split('.').collect();
    let version =
        matches!(parts.len(), 2 | 3) && parts.iter().all(|part| part.parse::<u32>().is_ok());
    version.then(|| parts[..2].join("."))
}

/// The files or trees of a version other than `own` that `text` cites, each
/// with its line.
fn foreign_citations(own: &str, text: &str) -> Vec<(usize, String)> {
    let numeric = |c: char| c.is_ascii_digit() || c == '.';
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut rest = line;
        let mut before = String::new();
        while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
            before.push_str(&rest[..start]);
            let tail = &rest[start..];
            let end = tail.find(|c| !numeric(c)).unwrap_or(tail.len());
            let run = tail[..end].trim_end_matches('.');
            let after = &tail[run.len()..];
            let document = DOCUMENTS.iter().any(|suffix| after.starts_with(suffix));
            let tree = after.starts_with('/') && TREES.iter().any(|tree| before.ends_with(tree));
            if (document || tree) && line_of(run).is_some_and(|version| version != own) {
                found.push((index + 1, run.to_owned()));
            }
            before.push_str(run);
            rest = after;
        }
    }
    found
}

fn findings(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut versions = 0usize;
    for tree in fs::read_dir(root.join(LANGUAGE)).expect("read the language directory") {
        let tree = tree.expect("language entry").path();
        if !tree.is_dir() {
            continue;
        }
        versions += 1;
        let own = tree
            .file_name()
            .expect("version name")
            .to_string_lossy()
            .into_owned();
        for file in fs::read_dir(&tree).expect("read a version") {
            let file = file.expect("version entry").path();
            let name = file.to_string_lossy().replace('\\', "/");
            if DOCUMENTS.iter().any(|suffix| name.ends_with(suffix)) {
                let text = fs::read_to_string(&file).expect("read a document");
                for (line, cited) in foreign_citations(&own, &text) {
                    found.push(format!("{name}:{line}: cites version {cited}"));
                }
            }
        }
    }
    assert!(versions > 0, "no version of the language under {LANGUAGE}/");
    found
}

#[test]
fn no_version_of_the_language_cites_the_files_of_another() {
    let found = findings(&crate::support::gate_root());
    assert!(
        found.is_empty(),
        "gate rule LANGUAGE-AUTONOMY: write the rule in the version itself:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_citation_of_another_version_is_found_and_other_numbers_are_not() {
    for cited in [
        "see `language/0.6/error.md`",
        "[the rule](../0.6/README.md)",
        "as `0.6.md` says",
        "the grammar of 0.6.ebnf",
        "in `language-0.5.0.md`",
        "0.7.md and then 0.6.md",
    ] {
        assert_eq!(foreign_citations("0.7", cited).len(), 1, "{cited}");
    }
    for allowed in [
        "`language/0.7/0.7.md` and [this](0.7.md#history)",
        "changed in 0.6.5, retained from 0.2/0.3",
        "`10.0.0.1/8` is masked to `10.0.0.0/8`",
        "since 0.6.",
    ] {
        assert!(foreign_citations("0.7", allowed).is_empty(), "{allowed}");
    }
}
