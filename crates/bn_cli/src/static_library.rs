// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one search for a static archive: the native runtime `bn_rt` and the
//! archive a library binding names. `bnc` links what it finds; `bni check`
//! and the `bnc` pre-check verify the same file against the binding.

use std::env;
use std::path::{Path, PathBuf};

/// Whether `bni check` searches release archives first: it verifies what a
/// default `bnc` build (optimized) links.
pub const CHECK_PREFERS_RELEASE: bool = true;

/// Where a library archive was looked for.
#[derive(Debug, Eq, PartialEq)]
pub enum ArchiveSearch {
    /// The archive to link and to verify.
    Found(PathBuf),
    /// Not found: the `<ARCHIVE>_LIB` setting and every path searched, in order.
    Missing {
        /// The environment setting that would name the archive.
        setting: String,
        /// Every path searched, in order.
        searched: Vec<PathBuf>,
    },
}

/// Searches for the archive a binding names: `<ARCHIVE>_LIB`, each
/// `--library-path` directory, `BN_HOME/share/bn/lib`, then beside the
/// executable, the installed layout and the build roots. `crate_dir` is the
/// calling crate's `CARGO_MANIFEST_DIR`, two levels below the workspace
/// root: the workspace `target` is spelled from it in a diagnostic.
///
/// # Errors
///
/// A catalog message when the archive name is not `[A-Za-z0-9_]+` (it would
/// escape the configured directories) or `<ARCHIVE>_LIB` names no file.
pub fn search_library_archive(
    archive: &str,
    library_paths: &[PathBuf],
    prefer_release: bool,
    crate_dir: &str,
) -> Result<ArchiveSearch, String> {
    if archive.is_empty()
        || !archive
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(bn_catalog::fill(
            "cli",
            "msg.native_archive_invalid",
            &[("archive", &archive)],
        ));
    }
    let setting = format!("{}_LIB", archive.to_ascii_uppercase());
    if let Some(path) = env::var_os(&setting) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(ArchiveSearch::Found(path));
        }
        return Err(bn_catalog::fill(
            "cli",
            "msg.native_archive_override_invalid",
            &[("setting", &setting), ("path", &path.display())],
        ));
    }
    let file_name = if cfg!(windows) {
        format!("{archive}.lib")
    } else {
        format!("lib{archive}.a")
    };
    let mut searched = Vec::new();
    for directory in library_paths {
        let path = directory.join(&file_name);
        if path.is_file() {
            return Ok(ArchiveSearch::Found(path));
        }
        searched.push(path);
    }
    if let Some(home) = bn_home() {
        let path = home.join("share/bn/lib").join(&file_name);
        if path.is_file() {
            return Ok(ArchiveSearch::Found(path));
        }
        searched.push(path);
    }
    match find_static_lib(&file_name, prefer_release, crate_dir) {
        Ok(path) => Ok(ArchiveSearch::Found(path)),
        Err(rest) => {
            searched.extend(rest);
            Ok(ArchiveSearch::Missing { setting, searched })
        }
    }
}

/// `BN_HOME`, when it is set and not empty.
#[must_use]
pub fn bn_home() -> Option<PathBuf> {
    env::var_os(bn_catalog::text("cli", "msg.bn_home"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn profile_order(prefer_release: bool) -> [&'static str; 2] {
    if prefer_release {
        ["release", "debug"]
    } else {
        ["debug", "release"]
    }
}

/// The `<root>/<profile>/<file_name>` paths, the preferred profile first.
fn root_candidates(roots: &[PathBuf], file_name: &str, prefer_release: bool) -> Vec<PathBuf> {
    profile_order(prefer_release)
        .into_iter()
        .flat_map(|profile| {
            roots
                .iter()
                .map(move |root| root.join(profile).join(file_name))
        })
        .collect()
}

/// `file_name` under the first of `roots` that holds it, the preferred
/// profile first.
#[must_use]
pub fn find_static_lib_in_roots(
    roots: &[PathBuf],
    file_name: &str,
    prefer_release: bool,
) -> Option<PathBuf> {
    root_candidates(roots, file_name, prefer_release)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// The build roots searched after the installed layout: this workspace's
/// `target` (`crate_dir` lives two levels below the root) and
/// `CARGO_TARGET_DIR`. No other repository is searched.
fn build_roots(crate_dir: &str) -> Vec<PathBuf> {
    let mut roots = vec![Path::new(crate_dir).join("../../target")];
    if let Ok(dir) = env::var(bn_catalog::text("cli", "msg.cargo_target_dir")) {
        roots.push(PathBuf::from(dir));
    }
    roots
}

/// `file_name` beside the executable, in the installed layout or in a build
/// root (see [`search_library_archive`] for `crate_dir`).
///
/// # Errors
///
/// When it is nowhere: every path searched, in order.
pub fn find_static_lib(
    file_name: &str,
    prefer_release: bool,
    crate_dir: &str,
) -> Result<PathBuf, Vec<PathBuf>> {
    let mut candidates = Vec::new();
    let preferred_profile = profile_order(prefer_release)[0];
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if is_other_profile(dir, preferred_profile) {
            candidates.push(dir.with_file_name(preferred_profile).join(file_name));
        }
        candidates.push(dir.join(file_name));
        if let Some(parent) = dir.parent() {
            if is_other_profile(parent, preferred_profile) {
                candidates.push(parent.with_file_name(preferred_profile).join(file_name));
            }
            candidates.push(parent.join(file_name));
            candidates.push(parent.join("lib").join(file_name));
            // Optional layout: keep BN-owned libs under share/bn/lib (arch-specific
            // .a still belongs in lib/ for FHS; this path is a fallback).
            candidates.push(parent.join("share").join("bn").join("lib").join(file_name));
        }
    }
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok(found.clone());
    }
    let roots = build_roots(crate_dir);
    if let Some(found) = find_static_lib_in_roots(&roots, file_name, prefer_release) {
        return Ok(found);
    }
    candidates.extend(root_candidates(&roots, file_name, prefer_release));
    Err(candidates)
}

/// Whether `dir` is a Cargo profile directory other than `preferred`.
fn is_other_profile(dir: &Path, preferred: &str) -> bool {
    let name = dir.file_name().and_then(|name| name.to_str());
    name != Some(preferred) && matches!(name, Some("debug" | "release"))
}

/// The searched paths of a missing archive, as a diagnostic lists them.
#[must_use]
pub fn searched_text(searched: &[PathBuf]) -> String {
    searched
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
