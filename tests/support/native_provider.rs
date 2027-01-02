// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared helpers for compiling and locating real C ABI-0 native providers
//! (both static archives and standalone shared objects) in integration tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{run, workspace_root};

const HEADER_MARK: &str = "/* Generated from crates/bn_abi_layout/src/lib.rs. Do not edit. */";
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

pub fn header_path() -> PathBuf {
    workspace_root().join("target/debug/bn_abi.h")
}

#[track_caller]
pub fn assert_generated_header(header: &Path) {
    assert!(
        header.is_file(),
        "generated bn_abi.h is missing: {}",
        header.display()
    );
    let text = fs::read_to_string(header).expect("read the generated header");
    assert!(
        text.starts_with(HEADER_MARK),
        "the header is not the generated file"
    );
    assert!(
        text.contains("bn_ctx") && text.contains("console_write"),
        "the header does not publish the context and console_write"
    );
}

pub fn target_dir() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub fn shared_lib_name(archive: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("lib{archive}.dylib")
    } else if cfg!(windows) {
        format!("{archive}.dll")
    } else {
        format!("lib{archive}.so")
    }
}

pub fn static_lib_name(archive: &str) -> String {
    if cfg!(windows) {
        format!("{archive}.lib")
    } else {
        format!("lib{archive}.a")
    }
}

pub fn set_owner_only_write_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("set owner-only write permissions");
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub fn format_hash_initializer(hash: &[u8; 32]) -> String {
    hash.iter()
        .map(|byte| format!("0x{byte:02x}u"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Compiles `source_text` into a standalone ABI-0 shared object at `output_path`.
#[track_caller]
pub fn compile_shared_provider(
    header: &Path,
    source_path: &Path,
    source_text: &str,
    output_path: &Path,
) {
    fs::write(source_path, source_text).expect("write shared provider C source");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("header directory");
    let mut cmd = Command::new(&cc_bin);
    cmd.args(["-Wall", "-Werror", "-shared"]);
    if !cfg!(windows) {
        cmd.arg("-fPIC");
    }
    cmd.arg("-I")
        .arg(include)
        .arg(source_path)
        .arg("-o")
        .arg(output_path);
    let out = run(&mut cmd, None, TOOL_TIMEOUT).expect("compile shared provider");
    assert!(
        out.status.success(),
        "failed to compile shared provider {}: {}",
        output_path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    set_owner_only_write_mode(output_path);
}

/// Compiles `source_text` into a static archive at `archive_path` using `AR` or `llvm-ar`.
#[track_caller]
pub fn compile_static_provider(
    header: &Path,
    source_path: &Path,
    source_text: &str,
    work_dir: &Path,
    archive_path: &Path,
) {
    fs::write(source_path, source_text).expect("write static provider C source");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let ar_bin = std::env::var("AR").unwrap_or_else(|_| "llvm-ar".to_string());
    let include = header.parent().expect("header directory");
    let stem = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("provider");
    let object = work_dir.join(format!("{stem}.o"));
    let mut compile_cmd = Command::new(&cc_bin);
    compile_cmd
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(include)
        .arg(source_path)
        .arg("-o")
        .arg(&object);
    let compiled =
        run(&mut compile_cmd, None, TOOL_TIMEOUT).expect("compile static provider object");
    assert!(
        compiled.status.success(),
        "failed to compile static provider {}: {}",
        source_path.display(),
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut ar_cmd = Command::new(&ar_bin);
    ar_cmd.arg("crs").arg(archive_path).arg(&object);
    let archived = run(&mut ar_cmd, None, TOOL_TIMEOUT).expect("archive static provider");
    assert!(
        archived.status.success(),
        "failed to archive static provider {}: {}",
        archive_path.display(),
        String::from_utf8_lossy(&archived.stderr)
    );
}
