// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `unsafe` code only where it is approved. The workspace denies
//! `unsafe_code`, so every use carries an `allow` or `expect` of that lint;
//! the gate finds those attributes in production sources and requires each
//! file to be listed in `tests/unsafe_locations.list`, which only shrinks.
//! A lint attribute reaches every module beneath it, so a module file
//! declared (`mod name;`) under an allowing attribute, or inside a file that
//! allows the lint for itself (`#![allow(unsafe_code)]`) or inherits it,
//! needs its own entry too.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const LIST: &str = "tests/unsafe_locations.list";
const SOURCE_ROOT: &str = "crates";
const LINT: &str = "unsafe_code";
const ATTRIBUTES: [&str; 2] = ["allow(", "expect("];
const INNER_ATTRIBUTES: [&str; 2] = ["#![allow(", "#![expect("];
/// Inner attributes by which an inheriting module turns the lint back on.
const DENYING_INNER_ATTRIBUTES: [&str; 2] = ["#![deny(", "#![forbid("];
/// Files whose child modules live beside them rather than in a folder named
/// after them.
const DIRECTORY_OWNERS: [&str; 3] = ["lib.rs", "main.rs", "mod.rs"];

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
    names_lint(source, &ATTRIBUTES)
}

/// Whether `source` allows or expects `unsafe_code` for the whole module
/// (`#![allow(unsafe_code)]`), which every child module inherits.
fn allows_unsafe_inside(source: &str) -> bool {
    names_lint(source, &INNER_ATTRIBUTES)
}

fn names_lint(source: &str, attributes: &[&str]) -> bool {
    let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
    attributes.iter().any(|attribute| {
        compact.match_indices(attribute).any(|(start, _)| {
            let rest = &compact[start + attribute.len()..];
            rest.split(')')
                .next()
                .is_some_and(|inside| inside.split(',').any(|item| item == LINT))
        })
    })
}

/// The name declared by an out-of-line module item (`pub(crate) mod name;`).
fn module_declaration(item: &str) -> Option<&str> {
    let item = item.trim();
    let rest = if let Some(rest) = item.strip_prefix("pub") {
        let rest = rest.trim_start();
        match rest.strip_prefix('(') {
            Some(scoped) => scoped.split_once(')')?.1.trim_start(),
            None => rest,
        }
    } else {
        item
    };
    let name = rest.strip_prefix("mod ")?.trim().strip_suffix(';')?.trim();
    let identifier = name.strip_prefix("r#").unwrap_or(name);
    (!identifier.is_empty()
        && identifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some(name)
}

/// A `mod name;` item and the file its `#[path = "..."]` attribute names.
struct ChildModule {
    name: String,
    path: Option<String>,
}

/// The value of a `#[path = "file.rs"]` attribute among `attributes`.
fn path_attribute(attributes: &str) -> Option<String> {
    attributes.lines().find_map(|line| {
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        let value = compact.strip_prefix("#[path=\"")?.strip_suffix("\"]")?;
        Some(value.to_owned())
    })
}

/// The out-of-line modules `source` declares that inherit an allowance of
/// `unsafe_code`: all of them when `whole_file` (the file allows the lint
/// for itself or inherits it), otherwise those whose own outer attributes
/// allow it (`#[allow(unsafe_code)]` on the line before `mod name;`).
fn inheriting_modules(source: &str, whole_file: bool) -> Vec<ChildModule> {
    let mut modules = Vec::new();
    let mut attributes = String::new();
    let mut open_brackets = 0_usize;
    for line in source.lines() {
        let trimmed = line.trim();
        if open_brackets > 0 || trimmed.starts_with("#[") {
            attributes.push_str(trimmed);
            attributes.push('\n');
            for c in trimmed.chars() {
                match c {
                    '[' => open_brackets += 1,
                    ']' => open_brackets = open_brackets.saturating_sub(1),
                    _ => {}
                }
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if let Some(name) = module_declaration(trimmed)
            && (whole_file || allows_unsafe(&attributes))
        {
            modules.push(ChildModule {
                name: name.strip_prefix("r#").unwrap_or(name).to_owned(),
                path: path_attribute(&attributes),
            });
        }
        attributes.clear();
    }
    modules
}

/// The file of `child` declared in `parent`, or the paths tried. A `#[path]`
/// attribute names a file relative to the parent's own folder.
fn module_file(parent: &Path, child: &ChildModule) -> Result<PathBuf, String> {
    let name = &child.name;
    if let Some(path) = &child.path {
        let file = parent.parent().unwrap_or(Path::new("")).join(path);
        return if file.is_file() {
            Ok(file)
        } else {
            Err(format!(
                "{}: mod {name} (tried {})",
                parent.display(),
                file.display()
            ))
        };
    }
    let file_name = parent
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .unwrap_or_default();
    let directory = parent.parent().unwrap_or(Path::new(""));
    let directory = if DIRECTORY_OWNERS.contains(&file_name) {
        directory.to_path_buf()
    } else {
        directory.join(parent.file_stem().unwrap_or_default())
    };
    let candidates = [
        directory.join(format!("{name}.rs")),
        directory.join(name).join("mod.rs"),
    ];
    candidates
        .iter()
        .find(|candidate| candidate.is_file())
        .cloned()
        .ok_or_else(|| {
            format!(
                "{}: mod {name} (tried {})",
                parent.display(),
                candidates
                    .iter()
                    .map(|candidate| candidate.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// Every production file where `unsafe_code` is allowed: by its own
/// attributes or inherited from the module that declares it. Module
/// declarations that resolve to no file are returned as errors.
fn unsafe_files(sources: &[PathBuf]) -> (BTreeSet<PathBuf>, Vec<String>) {
    let read = |path: &Path| {
        fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
    };
    let mut found = BTreeSet::new();
    let mut expanded = BTreeSet::new();
    let mut errors = Vec::new();
    let mut pending: Vec<(PathBuf, bool)> = sources
        .iter()
        .filter_map(|path| {
            let source = read(path);
            allows_unsafe(&source).then(|| (path.clone(), allows_unsafe_inside(&source)))
        })
        .collect();
    while let Some((path, whole_file)) = pending.pop() {
        let source = read(&path);
        // An inheriting module that denies the lint again holds no unsafe
        // code, and neither do its children.
        if !allows_unsafe(&source) && names_lint(&source, &DENYING_INNER_ATTRIBUTES) {
            continue;
        }
        found.insert(path.clone());
        // A file whose every child inherits is walked once.
        if whole_file && !expanded.insert(path.clone()) {
            continue;
        }
        for child in inheriting_modules(&source, whole_file) {
            match module_file(&path, &child) {
                Ok(file) if is_test_source(&file) => {}
                Ok(file) => pending.push((file, true)),
                Err(error) => errors.push(error),
            }
        }
    }
    (found, errors)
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
    let (files, unresolved) = unsafe_files(&sources);
    assert!(
        unresolved.is_empty(),
        "gate rule UNSAFE-LOCATIONS: module declarations under an allowance of unsafe code that name no file: {unresolved:?}"
    );
    let found: BTreeSet<String> = files
        .iter()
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

#[test]
fn a_module_declared_under_an_allowance_inherits_it() {
    let parent = "#[cfg(unix)]\n#[allow(unsafe_code)] // reason\nmod signal;\n\n\
                  pub(crate) mod session;\n#[allow(\n    unsafe_code,\n    reason = \"r\"\n)]\npub(super) mod raw;\n";
    let names = |whole_file| {
        inheriting_modules(parent, whole_file)
            .into_iter()
            .map(|child| child.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(false), ["signal", "raw"]);
    assert_eq!(names(true), ["signal", "session", "raw"]);
    let renamed = inheriting_modules(
        "#[cfg(windows)]\n#[path = \"fs_windows.rs\"]\nmod windows;\n",
        true,
    );
    assert_eq!(renamed[0].path.as_deref(), Some("fs_windows.rs"));
    assert!(allows_unsafe_inside("#![allow(unsafe_code)]\nmod a;"));
    assert!(!allows_unsafe_inside("#[allow(unsafe_code)]\nmod a;"));
    assert_eq!(
        module_declaration("pub(in crate::x) mod r#type;"),
        Some("r#type")
    );
    assert_eq!(module_declaration("mod inline {"), None);
    assert_eq!(module_declaration("let module = 1;"), None);
}

#[test]
fn child_module_files_resolve_beside_or_below_their_parent() {
    let root = std::env::temp_dir().join(format!("bn-unsafe-gate-{}", std::process::id()));
    let nested = root.join("src/terminal");
    fs::create_dir_all(nested.join("signal/deep")).expect("create the module tree");
    fs::write(
        root.join("src/lib.rs"),
        "#![allow(unsafe_code)]\nmod terminal;\n",
    )
    .expect("write lib.rs");
    fs::write(
        root.join("src/terminal.rs"),
        "mod plain;\nmod denied;\n#[allow(unsafe_code)]\nmod signal;\n#[path = \"terminal_os.rs\"]\nmod os;\n",
    )
    .expect("write terminal.rs");
    fs::write(nested.join("plain.rs"), "").expect("write plain.rs");
    fs::write(
        nested.join("denied.rs"),
        "#![deny(unsafe_code)]\nmod below;\n",
    )
    .expect("write denied.rs");
    fs::write(root.join("src/terminal_os.rs"), "").expect("write terminal_os.rs");
    fs::write(nested.join("signal.rs"), "mod deep;\n").expect("write signal.rs");
    fs::write(nested.join("signal/deep/mod.rs"), "").expect("write deep/mod.rs");
    fs::write(
        root.join("src/other.rs"),
        "#[allow(unsafe_code)]\nmod missing;\n",
    )
    .expect("write other.rs");
    let (files, errors) = unsafe_files(&[root.join("src/lib.rs"), root.join("src/other.rs")]);
    let names: BTreeSet<String> = files
        .iter()
        .filter_map(|path| path.strip_prefix(&root).ok())
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect();
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        names,
        BTreeSet::from(
            [
                "src/lib.rs",
                "src/other.rs",
                "src/terminal.rs",
                "src/terminal_os.rs",
                "src/terminal/plain.rs",
                "src/terminal/signal.rs",
                "src/terminal/signal/deep/mod.rs",
            ]
            .map(str::to_owned)
        )
    );
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("mod missing"), "{errors:?}");
}
