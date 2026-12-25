// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Dead C ABI gate. Every C export of `bn_rt`
//! (`#[unsafe(no_mangle)] pub extern "C" fn`) is reached by code `bnc`
//! emits (`crates/bn_llvm/src`), by the Wasm host (`bin/`), or by the
//! `PROGRAM_HOST` dispatch table (`crates/bn_rt/src/host_abi.rs`), or is
//! listed in `tests/abi_exports.list` with a category and a reason:
//!
//! - `debugger`: called by a person from a native debugger, as the book
//!   teaches (chapter 20);
//! - `library`: C ABI entry points called by companion standard library
//!   archives linking against `bn_rt`;
//! - `pending`: the half of a feature still to be wired, naming its bucket
//!   item. The `pending` entries only shrink.
//!
//! An unlisted export nothing reaches fails (remove it, or wire it); a
//! listed export that is now reached, or no longer exists, fails (remove its
//! line).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const LIST: &str = "tests/abi_exports.list";

fn files(directory: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.map(|entry| entry.expect("entry").path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(&path, extensions, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
        {
            out.push(path);
        }
    }
}

fn archive_exports(archive: &Path) -> BTreeSet<String> {
    let nm = ["llvm-nm", "nm"]
        .into_iter()
        .find_map(|name| {
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|directory| {
                        directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
                    })
                    .find(|path| path.is_file())
            })
        })
        .expect("llvm-nm or nm is required for the dead C ABI gate");
    let output = std::process::Command::new(nm)
        .arg("-g")
        .arg(archive)
        .output()
        .expect("run nm");
    assert!(
        output.status.success(),
        "nm {}: {}",
        archive.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            fields.windows(2).find_map(|pair| {
                (pair[0] == "T")
                    .then(|| pair[1].trim_start_matches('_'))
                    .filter(|name| name.starts_with("bn_rt_"))
                    .map(str::to_owned)
            })
        })
        .collect()
}

/// The C exports of `bn_rt`, read from the built archive
/// (`nm -g`, as the ABI gate of `compiler_capabilities.rs` does), so the
/// exports a macro generates are seen too.
fn exports() -> BTreeSet<String> {
    let rt_archive = crate::support::runtime_archive("bn_rt");
    archive_exports(&rt_archive)
}

/// Every word of the code that can reach an export.
fn reaching_words(root: &Path) -> BTreeSet<String> {
    let mut sources = Vec::new();
    files(&root.join("crates/bn_llvm/src"), &["rs"], &mut sources);
    files(&root.join("bin"), &["rs", "js", "mjs"], &mut sources);
    sources.push(root.join("crates/bn_rt/src/host_abi.rs"));
    sources
        .iter()
        .flat_map(|path| {
            fs::read_to_string(path)
                .expect("read reaching source")
                .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .filter(|word| word.starts_with("bn_rt_"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_bn_rt_export_is_reached_or_listed() {
    let root = crate::support::gate_root();
    let exports = exports();
    let reached = reaching_words(&root);
    let listed_text = fs::read_to_string(root.join(LIST)).expect("read the list");
    let mut report = Vec::new();
    let mut listed = BTreeSet::new();
    for entry in listed_text
        .lines()
        .filter(|entry| !entry.is_empty() && !entry.starts_with('#'))
    {
        let mut parts = entry.splitn(3, '\t');
        let (Some(symbol), Some(category), Some(reason)) =
            (parts.next(), parts.next(), parts.next())
        else {
            report.push(format!("`{entry}` is not `symbol<TAB>category<TAB>reason`"));
            continue;
        };
        if !matches!(category, "debugger" | "library" | "pending") || reason.trim().is_empty() {
            report.push(format!(
                "`{entry}` needs a category (debugger, library, pending) and a reason"
            ));
        }
        if !listed.insert(symbol.to_owned()) {
            report.push(format!("{symbol}: listed twice; remove the copy"));
        }
    }
    for symbol in &exports {
        if !reached.contains(symbol) && !listed.contains(symbol) {
            report.push(format!(
                "{symbol}: no emitted code or Wasm host reaches it; remove it or wire it"
            ));
        }
    }
    for symbol in &listed {
        if !exports.contains(symbol) {
            report.push(format!(
                "{symbol}: listed but no longer exported; remove its line"
            ));
        } else if reached.contains(symbol) {
            report.push(format!(
                "{symbol}: now reached by emitted code; remove its line"
            ));
        }
    }
    assert!(
        report.is_empty(),
        "gate rule ABI-EXPORTS-REACHED: {LIST}:\n{}",
        report.join("\n")
    );
}
