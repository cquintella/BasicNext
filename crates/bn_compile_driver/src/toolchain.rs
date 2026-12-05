//! Discovery of the external compiler toolchain: clang and `libbn_rt.a`,
//! from `BN_*` environment variables, the toolchain configuration file and
//! PATH.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(crate) fn configured_clang() -> Result<String, String> {
    Ok(toolchain_value("clang")?.unwrap_or_else(|| "clang".into()))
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

pub(crate) fn find_static_lib_in_roots(
    roots: &[PathBuf],
    file_name: &str,
    prefer_release: bool,
) -> Option<PathBuf> {
    root_candidates(roots, file_name, prefer_release)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// The build roots `bnc` searches after the installed layout: this
/// workspace's `target` (this crate lives two levels below the root) and
/// `CARGO_TARGET_DIR`. No other repository is searched.
fn build_roots() -> Vec<PathBuf> {
    let mut roots = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")];
    if let Ok(dir) = env::var(bn_catalog::text("cli", "msg.cargo_target_dir")) {
        roots.push(PathBuf::from(dir));
    }
    roots
}

/// `file_name` beside the executable, in the installed layout or in a build
/// root; when it is nowhere, every path searched, in order.
fn find_static_lib(file_name: &str, prefer_release: bool) -> Result<PathBuf, Vec<PathBuf>> {
    let mut candidates = Vec::new();
    let preferred_profile = profile_order(prefer_release)[0];
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if dir.file_name().and_then(|name| name.to_str()) != Some(preferred_profile)
            && matches!(
                dir.file_name().and_then(|name| name.to_str()),
                Some("debug" | "release")
            )
        {
            candidates.push(dir.with_file_name(preferred_profile).join(file_name));
        }
        candidates.push(dir.join(file_name));
        if let Some(parent) = dir.parent() {
            if parent.file_name().and_then(|name| name.to_str()) != Some(preferred_profile)
                && matches!(
                    parent.file_name().and_then(|name| name.to_str()),
                    Some("debug" | "release")
                )
            {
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
    let roots = build_roots();
    if let Some(found) = find_static_lib_in_roots(&roots, file_name, prefer_release) {
        return Ok(found);
    }
    candidates.extend(root_candidates(&roots, file_name, prefer_release));
    Err(candidates)
}

/// The searched paths of a missing archive, as a diagnostic lists them.
fn searched_text(searched: &[PathBuf]) -> String {
    searched
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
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
    if let Some(home) =
        env::var_os(bn_catalog::text("cli", "msg.bn_home")).filter(|value| !value.is_empty())
    {
        let home = PathBuf::from(home);
        for subdir in ["lib", "share/bn/lib"] {
            let candidate = home.join(subdir).join(file_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
            searched.push(candidate);
        }
    }
    find_static_lib(file_name, prefer_release).map_err(|rest| {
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

pub(crate) fn configured_library_archive(
    archive: &str,
    library_paths: &[PathBuf],
    prefer_release: bool,
) -> Result<PathBuf, String> {
    // Do not let a malformed IR archive name escape the configured directory.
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
            return Ok(path);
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
            return Ok(path);
        }
        searched.push(path);
    }
    if let Some(home) =
        env::var_os(bn_catalog::text("cli", "msg.bn_home")).filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(home).join("share/bn/lib").join(&file_name);
        if path.is_file() {
            return Ok(path);
        }
        searched.push(path);
    }
    find_static_lib(&file_name, prefer_release).map_err(|rest| {
        searched.extend(rest);
        bn_catalog::fill(
            "cli",
            "msg.native_archive_missing",
            &[
                ("archive", &archive),
                ("setting", &setting),
                ("searched", &searched_text(&searched)),
            ],
        )
    })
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
