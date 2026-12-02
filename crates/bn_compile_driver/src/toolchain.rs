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

pub(crate) fn find_static_lib_in_roots(
    roots: &[PathBuf],
    file_name: &str,
    prefer_release: bool,
) -> Option<PathBuf> {
    let profiles = profile_order(prefer_release);
    for profile in profiles {
        for root in roots {
            let candidate = root.join(profile).join(file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_static_lib(file_name: &str, prefer_release: bool) -> Option<PathBuf> {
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
    if let Some(found) = candidates.into_iter().find(|path| path.is_file()) {
        return Some(found);
    }
    // Workspace target directory (this crate lives two levels below the root).
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut roots = vec![
        workspace.join("target"),
        workspace.join("../bnstandardlibs/target"),
    ];
    if let Ok(dir) = env::var(bn_catalog::text("cli", "msg.cargo_target_dir")) {
        roots.push(PathBuf::from(dir));
    }
    find_static_lib_in_roots(&roots, file_name, prefer_release)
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
    if let Some(home) =
        env::var_os(bn_catalog::text("cli", "msg.bn_home")).filter(|value| !value.is_empty())
    {
        let home = PathBuf::from(home);
        for subdir in ["lib", "share/bn/lib"] {
            let candidate = home.join(subdir).join(file_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    find_static_lib(file_name, prefer_release).ok_or_else(|| "libbn_rt.a not found; install it under $PREFIX/lib (scripts/install.sh) or build the bn_rt crate (cargo build -p bn_rt) / set BN_RT_LIB".into())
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
    for directory in library_paths {
        let path = directory.join(&file_name);
        if path.is_file() {
            return Ok(path);
        }
    }
    if let Some(home) =
        env::var_os(bn_catalog::text("cli", "msg.bn_home")).filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(home).join("share/bn/lib").join(&file_name);
        if path.is_file() {
            return Ok(path);
        }
    }
    find_static_lib(&file_name, prefer_release).ok_or_else(|| {
        bn_catalog::fill(
            "cli",
            "msg.native_archive_missing",
            &[("archive", &archive), ("setting", &setting)],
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
