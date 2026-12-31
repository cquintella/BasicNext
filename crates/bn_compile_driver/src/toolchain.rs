//! Discovery of the external compiler toolchain: clang and `libbn_rt.a`,
//! from `BN_*` environment variables, the toolchain configuration file and
//! PATH.

use std::{env, fs, path::PathBuf};

#[cfg(test)]
pub(crate) use bn_cli::static_library::find_static_lib_in_roots;
#[cfg(test)]
use bn_cli::static_library::{ArchiveSearch, search_library_archive};
use bn_cli::static_library::{bn_home, find_static_lib, searched_text};

#[cfg(debug_assertions)]
const WORKSPACE_CRATE_DIR: Option<&str> = Some(env!("CARGO_MANIFEST_DIR"));
#[cfg(not(debug_assertions))]
const WORKSPACE_CRATE_DIR: Option<&str> = None;

pub(crate) fn configured_clang() -> Result<String, String> {
    Ok(toolchain_value("clang")?.unwrap_or_else(|| "clang".into()))
}

pub(crate) fn configured_bn_rt_lib(prefer_release: bool) -> Result<PathBuf, String> {
    if let Ok(path) = env::var("BN_RT_LIB") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("BN_RT_LIB is not a file: {}", path.display()));
    }
    let file_name = if cfg!(windows) {
        "bn_rt.lib"
    } else {
        "libbn_rt.a"
    };
    let mut searched = Vec::new();
    if let Some(home) = bn_home() {
        for subdir in ["lib", "share/bn/lib"] {
            let candidate = home.join(subdir).join(file_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
            searched.push(candidate);
        }
    }
    find_static_lib(file_name, prefer_release, WORKSPACE_CRATE_DIR).map_err(|rest| {
        searched.extend(rest);
        bn_catalog::fill(
            "cli",
            "msg.runtime_archive_missing",
            &[
                ("file", &file_name),
                ("searched", &searched_text(&searched)),
            ],
        )
    })
}

pub(crate) fn missing_library_archive_message(
    archive: &str,
    setting: &str,
    searched: &[PathBuf],
) -> String {
    bn_catalog::fill(
        "cli",
        "msg.native_archive_missing",
        &[
            ("archive", &archive),
            ("setting", &setting),
            ("searched", &searched_text(searched)),
        ],
    )
}

/// The archive a library binding names, as `bnc` links it.
///
/// # Errors
///
/// The catalog message of an invalid name or setting, or of a missing archive
/// with every path searched.
#[cfg(test)]
pub(crate) fn configured_library_archive(
    archive: &str,
    library_paths: &[PathBuf],
    prefer_release: bool,
) -> Result<PathBuf, String> {
    match search_library_archive(archive, library_paths, prefer_release, WORKSPACE_CRATE_DIR)? {
        ArchiveSearch::Found(path) => Ok(path),
        ArchiveSearch::Missing { setting, searched } => Err(missing_library_archive_message(
            archive, &setting, &searched,
        )),
    }
}

pub(crate) fn toolchain_value(key: &str) -> Result<Option<String>, String> {
    let Ok(config) = fs::read_to_string("config.toml") else {
        return Ok(None);
    };
    let prefix = format!("{key} = ");
    let mut in_toolchain = false;
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_toolchain = line == "[toolchain]";
            continue;
        }
        if !in_toolchain {
            continue;
        }
        let Some(value) = line.strip_prefix(&prefix) else {
            continue;
        };
        let Some(value) = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
        else {
            return Err(format!("toolchain.{key} must be a quoted command"));
        };
        if value.is_empty() {
            return Err(format!("toolchain.{key} must not be empty"));
        }
        return Ok(Some(value.into()));
    }
    Ok(None)
}
