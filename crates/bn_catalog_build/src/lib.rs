// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The catalog generator, run by a build script: the core's (`bn_catalog`,
//! over `share/bn/catalog/`) and each library's (over its own `catalog/`).
//! One module per file, one `&str` constant per entry, so a reference to a
//! missing entry is a compile error; plus the embedded files and the sorted
//! entry table a `bn_catalog::Catalog` searches. The core and a library use
//! the same generator and the same format: neither knows the other's texts.

#![expect(
    clippy::panic,
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::print_stdout,
    reason = "a build script talks to Cargo on stdout and reports a malformed catalog by failing the build"
)]

mod entry_format;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub use entry_format::{const_name, escape, parse};

/// The file the generated code is written to, in `OUT_DIR`.
pub const GENERATED_FILE: &str = "catalog.rs";

/// The extension of a catalog file.
const CATALOG_EXTENSION: &str = "txt";

/// Generates the code of the catalog folder `catalog` into
/// `$OUT_DIR/catalog.rs`, and tells Cargo to rerun when it changes.
///
/// # Panics
///
/// When the folder cannot be read or a file is malformed: the build fails
/// with the file and the reason.
pub fn generate(catalog: &Path) {
    let catalog = catalog
        .canonicalize()
        .unwrap_or_else(|_| catalog.to_path_buf());
    println!("cargo:rerun-if-changed={}", catalog.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&catalog)
        .unwrap_or_else(|error| panic!("{}: {error}", catalog.display()))
        .map(|entry| entry.expect("catalog entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == CATALOG_EXTENSION)
        })
        .collect();
    files.sort();
    let mut out = String::new();
    let mut table: Vec<(String, String, String)> = Vec::new();
    out.push_str(
        "/// `(domain, contents)` of every catalog file.\npub const FILES: &[(&str, &str)] = &[\n",
    );
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(
            out,
            "    ({:?}, include_str!({:?})),",
            domain(path),
            path.display().to_string()
        );
    }
    out.push_str("];\n\n");
    for path in &files {
        let domain = domain(path);
        let contents =
            fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let entries =
            parse(&contents).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        let _ = writeln!(
            out,
            "/// The entries of the catalog file `{domain}.txt`.\npub mod {domain} {{"
        );
        for (key, value) in &entries {
            let name = const_name(key);
            if let Some(previous) = names.insert(name.clone(), key) {
                panic!(
                    "{}: keys `{previous}` and `{key}` both name the constant {name}",
                    path.display()
                );
            }
            let _ = writeln!(
                out,
                "    /// `{key}`\n    pub const {name}: &str = {value:?};"
            );
            table.push((domain.clone(), (*key).to_owned(), value.clone()));
        }
        out.push_str("}\n\n");
    }
    table.sort();
    out.push_str(
        "/// Every `(domain, key, value)`, sorted by domain and key.\npub const ENTRIES: &[(&str, &str, &str)] = &[\n",
    );
    for (domain, key, value) in &table {
        let _ = writeln!(out, "    ({domain:?}, {key:?}, {value:?}),");
    }
    out.push_str("];\n");
    let target = PathBuf::from(std::env::var_os("OUT_DIR").expect("out dir")).join(GENERATED_FILE);
    fs::write(&target, out).unwrap_or_else(|error| panic!("{}: {error}", target.display()));
}

/// The domain of a catalog file: its stem, which must be a Rust identifier.
fn domain(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    assert!(
        !stem.is_empty()
            && stem.starts_with(|character: char| character.is_ascii_lowercase())
            && stem.chars().all(|character| character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'),
        "{}: a catalog file name is a lower-case identifier",
        path.display()
    );
    stem.to_owned()
}
