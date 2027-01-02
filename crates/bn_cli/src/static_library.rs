// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one search for a static archive: the native runtime `bn_rt` and the
//! archive a library binding names. `bnc` stages and verifies each archive
//! into its private build directory before linking; `bni check` and `bnc`
//! share this lookup so both verify the same file.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

/// Upper bound on a static archive staged into the private build directory
/// (512 MiB; accommodates debug archives while refusing unbounded disk writes).
pub const MAX_STAGED_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

/// Whether `bni check` searches release archives first: it verifies what a
/// default `bnc` build (optimized) links.
pub const CHECK_PREFERS_RELEASE: bool = true;

/// Whether this binary is a development build that may fall back to the
/// compile-time workspace `target` directory (`CARGO_MANIFEST_DIR/../../target`).
/// Shipped release builds never search the build machine's workspace path;
/// explicit runtime opt-in remains available via `CARGO_TARGET_DIR`,
/// `BN_RT_LIB`, `<ARCHIVE>_LIB`, or `--library-path`.
pub const SEARCH_WORKSPACE_TARGET: bool = cfg!(debug_assertions);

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

/// The platform static archive filename (`lib<archive>.a` on Unix,
/// `<archive>.lib` on Windows).
#[must_use]
pub fn archive_file_name(archive: &str) -> String {
    if cfg!(windows) {
        format!("{archive}.lib")
    } else {
        format!("lib{archive}.a")
    }
}

/// Copies a static archive from `source` into a newly created private file
/// `destination` (`create_new`, mode `0o600` on Unix) in a single non-blocking
/// open of `source`. Checks on the open file handle that `source` is a regular
/// file within [`MAX_STAGED_ARCHIVE_BYTES`] and removes `destination` on error.
///
/// # Errors
///
/// Returns a catalog-formatted message when `source` cannot be opened, is not
/// a regular file, exceeds [`MAX_STAGED_ARCHIVE_BYTES`], or cannot be copied
/// to `destination`.
pub fn stage_archive_file(source: &Path, destination: &Path) -> Result<(), String> {
    stage_archive_file_bounded(source, destination, MAX_STAGED_ARCHIVE_BYTES)
}

fn stage_archive_file_bounded(
    source: &Path,
    destination: &Path,
    max_bytes: u64,
) -> Result<(), String> {
    let mut read_options = fs::OpenOptions::new();
    read_options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        read_options.custom_flags(libc::O_NONBLOCK);
    }
    let input = read_options
        .open(source)
        .map_err(|error| stage_error(source, &error))?;
    let metadata = input
        .metadata()
        .map_err(|error| stage_error(source, &error))?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(stage_error(
            source,
            &io::Error::from(io::ErrorKind::InvalidInput),
        ));
    }
    let mut write_options = fs::OpenOptions::new();
    write_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        write_options.mode(0o600);
    }
    let mut output = write_options
        .open(destination)
        .map_err(|error| stage_error(destination, &error))?;
    let copy_result = (|| -> Result<(), String> {
        let mut bounded = input.take(max_bytes.saturating_add(1));
        let copied =
            io::copy(&mut bounded, &mut output).map_err(|error| stage_error(source, &error))?;
        if copied > max_bytes {
            return Err(stage_error(
                source,
                &io::Error::from(io::ErrorKind::InvalidInput),
            ));
        }
        output
            .flush()
            .map_err(|error| stage_error(destination, &error))?;
        Ok(())
    })();
    if copy_result.is_err() {
        drop(output);
        let _ = fs::remove_file(destination);
    }
    copy_result
}

fn stage_error(path: &Path, error: &io::Error) -> String {
    bn_catalog::fill(
        "cli",
        "msg.archive_stage_failed",
        &[("path", &path.display()), ("error", error)],
    )
}

/// Searches for the archive a binding names: `<ARCHIVE>_LIB`, each
/// `--library-path` directory, `BN_HOME/share/bn/lib`, then beside the
/// executable, the installed layout and the build roots. `crate_dir` is the
/// calling crate's `CARGO_MANIFEST_DIR` in development builds (`None` in
/// shipped release builds).
///
/// # Errors
///
/// A catalog message when the archive name is not `[A-Za-z0-9_]+` (it would
/// escape the configured directories) or `<ARCHIVE>_LIB` names no file.
pub fn search_library_archive(
    archive: &str,
    library_paths: &[PathBuf],
    prefer_release: bool,
    crate_dir: Option<&str>,
) -> Result<ArchiveSearch, String> {
    require_archive_name(archive)?;
    let setting = archive_setting(archive);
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
    let file_name = archive_file_name(archive);
    let mut searched = Vec::new();
    for directory in library_paths {
        let path = directory.join(&file_name);
        if path.is_file() {
            return Ok(ArchiveSearch::Found(path));
        }
        searched.push(path);
    }
    match search_toolchain_archive(archive, prefer_release, crate_dir)? {
        ArchiveSearch::Missing {
            setting,
            searched: rest,
        } => {
            searched.extend(rest);
            Ok(ArchiveSearch::Missing { setting, searched })
        }
        found @ ArchiveSearch::Found(_) => Ok(found),
    }
}

/// The `<ARCHIVE>_LIB` setting that names an archive.
fn archive_setting(archive: &str) -> String {
    format!("{}_LIB", archive.to_ascii_uppercase())
}

/// Refuses an archive name that would escape the searched directories.
fn require_archive_name(archive: &str) -> Result<(), String> {
    let valid = !archive.is_empty()
        && archive
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if valid {
        return Ok(());
    }
    Err(bn_catalog::fill(
        "cli",
        "msg.native_archive_invalid",
        &[("archive", &archive)],
    ))
}

/// [`search_library_archive`] without what the user names for one library
/// (`<ARCHIVE>_LIB`, `--library-path`): only the archives of the toolchain,
/// the ones `--sandbox` links.
///
/// # Errors
///
/// A catalog message when the archive name is not `[A-Za-z0-9_]+`.
pub fn search_toolchain_archive(
    archive: &str,
    prefer_release: bool,
    crate_dir: Option<&str>,
) -> Result<ArchiveSearch, String> {
    require_archive_name(archive)?;
    let setting = archive_setting(archive);
    let file_name = archive_file_name(archive);
    let mut searched = Vec::new();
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

/// The build roots searched after the installed layout: in development builds
/// (`include_workspace_target == true`), this workspace's `target`
/// (`crate_dir/../../target`), followed by an explicit non-empty
/// `CARGO_TARGET_DIR`. Release builds pass `include_workspace_target == false`
/// and `crate_dir == None`, so shipped binaries never search their build
/// machine's workspace path. No other repository is searched.
#[must_use]
pub fn build_roots_with(
    crate_dir: Option<&str>,
    cargo_target_dir: Option<&OsStr>,
    include_workspace_target: bool,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if include_workspace_target && let Some(dir) = crate_dir.filter(|value| !value.is_empty()) {
        roots.push(Path::new(dir).join("../../target"));
    }
    if let Some(dir) = cargo_target_dir.filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(dir));
    }
    roots
}

fn build_roots(crate_dir: Option<&str>) -> Vec<PathBuf> {
    let target_dir = env::var_os(bn_catalog::text("cli", "msg.cargo_target_dir"));
    build_roots_with(crate_dir, target_dir.as_deref(), SEARCH_WORKSPACE_TARGET)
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
    crate_dir: Option<&str>,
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

#[cfg(test)]
#[path = "static_library_tests.rs"]
mod tests;
