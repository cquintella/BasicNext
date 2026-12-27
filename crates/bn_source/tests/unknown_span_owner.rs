// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The span of code without a source text has one maker, `Span::unknown`: a
//! position at line 1, column 1 of the unknown source, written outside
//! `bn_source`, is a copy. A position of the unknown source elsewhere is not: a
//! test may place one.

use std::path::{Path, PathBuf};
use std::{fs, io};

const OWNER: &str = "crates/bn_source/";
const ROOTS: [&str; 3] = ["crates", "libraries", "tests"];

fn rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// The lines of a literal `Position`, `source_id` to `column`.
const POSITION_LINES: usize = 5;

/// The lines of `text` where a literal position of the unknown source starts, at
/// line 1 and column 1.
fn copies(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines
        .windows(POSITION_LINES)
        .enumerate()
        .filter(|(_, position)| {
            position
                .first()
                .is_some_and(|line| line.starts_with("source_id:") && line.contains("UNKNOWN"))
                && position.contains(&"line: 1,")
                && position.contains(&"column: 1,")
        })
        .map(|(index, _)| index + 1)
        .collect()
}

#[test]
fn only_bn_source_builds_the_unknown_span() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for directory in ROOTS {
        rust_files(&root.join(directory), &mut files)?;
    }
    let mut found = Vec::new();
    for file in &files {
        let name = file
            .strip_prefix(&root)
            .map_err(io::Error::other)?
            .to_string_lossy()
            .replace('\\', "/");
        if name.starts_with(OWNER) {
            continue;
        }
        let text = fs::read_to_string(file)?;
        found.extend(
            copies(&text)
                .into_iter()
                .map(|line| format!("{name}:{line}")),
        );
    }
    assert!(
        found.is_empty(),
        "use Span::unknown() instead of a copy: {}",
        found.join(", ")
    );
    Ok(())
}

#[test]
fn a_planted_copy_is_found_and_a_placed_position_is_not() {
    let planted = |source: &str, line: usize| {
        format!(
            "Position {{\n    source_id: {source},\n    revision: Position::UNKNOWN_REVISION,\n    \
             offset: 0,\n    line: {line},\n    column: 1,\n}}"
        )
    };
    assert_eq!(
        copies(&planted("bn_source::Position::UNKNOWN_SOURCE", 1)),
        [2]
    );
    assert_eq!(copies(&planted("SourceId::UNKNOWN", 1)), [2]);
    assert!(copies(&planted("SourceId::UNKNOWN", 7)).is_empty());
}
