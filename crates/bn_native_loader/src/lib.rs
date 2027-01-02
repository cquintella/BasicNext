// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Core native provider shared-object loader shared by `bni` and `bn_rt`
//! startup.

mod dispatch;
mod file_checks;
mod flat_args;
pub mod object_file;
mod os;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub use dispatch::supports_signature;
pub use os::{SymbolPtr, call_symbol};

/// Request to resolve, verify, and load one native provider shared object.
#[derive(Clone, Copy, Debug)]
pub struct ProviderRequest<'a> {
    pub archive: &'a str,
    pub expected_abi: u32,
    pub expected_hash: [u8; 32],
    pub required_symbols: &'a [&'a str],
}

/// A verified native provider loaded into the current process and never
/// unloaded.
#[derive(Clone, Debug)]
pub struct LoadedProvider {
    archive: String,
    path: PathBuf,
    symbols: BTreeMap<String, SymbolPtr>,
}

impl LoadedProvider {
    #[must_use]
    pub fn archive(&self) -> &str {
        &self.archive
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn symbol(&self, name: &str) -> Option<SymbolPtr> {
        self.symbols.get(name).copied()
    }
}

/// Where a native library may be loaded from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryOrigin {
    /// The native home, then `host.libraries.native_roots`.
    HomeAndConfigured,
    /// The native home only, as under `--sandbox`.
    HomeOnly,
}

/// Why loading a native provider shared object was refused before `Start`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoadRefusal {
    LibraryPathEnvSet,
    InvalidArchiveName {
        archive: String,
    },
    Missing {
        archive: String,
    },
    Symlink {
        archive: String,
        path: PathBuf,
    },
    NotRegularFile {
        archive: String,
        path: PathBuf,
    },
    UnsafePermissions {
        archive: String,
        path: PathBuf,
    },
    OpenFailed {
        archive: String,
        path: PathBuf,
        detail: String,
    },
    MissingLibraryInfo {
        archive: String,
        symbol: String,
    },
    UnservedAbi {
        archive: String,
        symbol: String,
        found: u32,
        expected: u32,
        host: u32,
    },
    InterfaceHashMismatch {
        archive: String,
        symbol: String,
        found: [u8; 32],
        expected: [u8; 32],
    },
    MissingSymbol {
        archive: String,
        symbol: String,
    },
    /// Under `--sandbox`, a library that is not in the native home.
    SandboxOrigin {
        archive: String,
    },
    /// Under `--sandbox`, a library that runs native code the program chooses.
    SandboxNativeCode {
        library: String,
    },
}

impl fmt::Display for LoadRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::LibraryPathEnvSet => {
                bn_catalog::text("modules", "loader.error.library_path_env").to_owned()
            }
            Self::InvalidArchiveName { archive } => bn_catalog::fill(
                "modules",
                "loader.error.invalid_archive",
                &[("archive", archive)],
            ),
            Self::Missing { archive } => {
                bn_catalog::fill("modules", "loader.error.missing", &[("archive", archive)])
            }
            Self::Symlink { archive, path } => bn_catalog::fill(
                "modules",
                "loader.error.symlink",
                &[("archive", archive), ("path", &path.display())],
            ),
            Self::NotRegularFile { archive, path } => bn_catalog::fill(
                "modules",
                "loader.error.not_regular_file",
                &[("archive", archive), ("path", &path.display())],
            ),
            Self::UnsafePermissions { archive, path } => bn_catalog::fill(
                "modules",
                "loader.error.unsafe_permissions",
                &[("archive", archive), ("path", &path.display())],
            ),
            Self::OpenFailed {
                archive,
                path,
                detail,
            } => bn_catalog::fill(
                "modules",
                "loader.error.open_failed",
                &[
                    ("archive", archive),
                    ("path", &path.display()),
                    ("detail", detail),
                ],
            ),
            Self::MissingLibraryInfo { archive, symbol } => bn_catalog::fill(
                "modules",
                "loader.error.missing_library_info",
                &[("archive", archive), ("symbol", symbol)],
            ),
            Self::UnservedAbi {
                archive,
                symbol,
                found,
                expected,
                host,
            } => bn_catalog::fill(
                "modules",
                "loader.error.unserved_abi",
                &[
                    ("archive", archive),
                    ("symbol", symbol),
                    ("found", found),
                    ("expected", expected),
                    ("host", host),
                ],
            ),
            Self::InterfaceHashMismatch {
                archive,
                symbol,
                found,
                expected,
            } => {
                let found_hex = format_hash(found);
                let expected_hex = format_hash(expected);
                bn_catalog::fill(
                    "modules",
                    "loader.error.interface_hash_mismatch",
                    &[
                        ("archive", archive),
                        ("symbol", symbol),
                        ("found", &found_hex),
                        ("expected", &expected_hex),
                    ],
                )
            }
            Self::MissingSymbol { archive, symbol } => bn_catalog::fill(
                "modules",
                "loader.error.missing_symbol",
                &[("archive", archive), ("symbol", symbol)],
            ),
            Self::SandboxOrigin { archive } => bn_catalog::fill(
                "modules",
                "loader.error.sandbox_origin",
                &[("archive", archive)],
            ),
            Self::SandboxNativeCode { library } => bn_catalog::fill(
                "modules",
                "loader.error.sandbox_native_code",
                &[("library", library)],
            ),
        };
        formatter.write_str(&message)
    }
}

impl std::error::Error for LoadRefusal {}

/// Formats `refusal` as the canonical `error[LIBRARY_LOAD_REFUSED]: ...` line
/// shared by `bni` and dynamically-loaded `bnc` executables.
#[must_use]
pub fn format_diagnostic(refusal: &LoadRefusal) -> String {
    bn_catalog::fill("modules", "loader.refused_line", &[("detail", refusal)])
}

/// Target subdirectory `<os>-<arch>` under each native root.
#[must_use]
pub fn host_target_dir() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Platform shared-object filename for `archive`.
#[must_use]
pub fn shared_library_file_name(archive: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("lib{archive}.dylib")
    } else if cfg!(windows) {
        format!("{archive}.dll")
    } else {
        format!("lib{archive}.so")
    }
}

/// Canonical `bn_<lib>_library_info` symbol name for `archive`.
#[must_use]
pub fn library_info_symbol(archive: &str) -> String {
    if archive.starts_with("bn_") {
        format!("{archive}_library_info")
    } else {
        format!("bn_{archive}_library_info")
    }
}

/// Native home directory for `bni`, derived strictly from the canonical path of
/// the running executable (never from `BN_HOME` or any environment variable).
#[must_use]
pub fn bni_native_home() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::canonicalize(path).ok())?;
    let exe_dir = exe.parent()?;
    if exe_dir.file_name().is_some_and(|name| name == "bin") {
        exe_dir.parent().map(|prefix| prefix.join("lib"))
    } else {
        Some(exe_dir.join("lib"))
    }
}

/// Native home directory for a `bnc --dynamic-libraries` executable:
/// `<executable directory>/lib`, searching `<executable directory>/lib/<os>-<arch>/`
/// (never from the environment).
#[must_use]
pub fn bnc_native_home() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::canonicalize(path).ok())?;
    exe.parent().map(|dir| dir.join("lib"))
}

/// Resolves, verifies, and loads one native provider shared object before
/// `Start` executes. [`LibraryOrigin::HomeOnly`] leaves the
/// configured roots out: native code reaches the system without the sandbox.
///
/// # Errors
///
/// Returns a [`LoadRefusal`] when `BN_LIBRARY_PATH` is set, the provider is
/// missing, any path component is a symlink/reparse point or non-regular file,
/// permissions or ownership are unsafe, the ABI or interface hash disagrees, or
/// a required symbol is missing.
pub fn load_provider(
    native_home: Option<&Path>,
    configured_roots: &[PathBuf],
    origin: LibraryOrigin,
    request: &ProviderRequest<'_>,
) -> Result<LoadedProvider, LoadRefusal> {
    let env_key = bn_catalog::text("modules", "loader.env_library_path");
    if std::env::var_os(env_key).is_some_and(|value| !value.is_empty()) {
        return Err(LoadRefusal::LibraryPathEnvSet);
    }
    if !is_valid_archive_name(request.archive) {
        return Err(LoadRefusal::InvalidArchiveName {
            archive: request.archive.to_owned(),
        });
    }
    let info_symbol = library_info_symbol(request.archive);
    if !bn_abi::abi_served_by(bn_abi::ABI_VERSION, request.expected_abi) {
        return Err(LoadRefusal::UnservedAbi {
            archive: request.archive.to_owned(),
            symbol: info_symbol,
            found: request.expected_abi,
            expected: request.expected_abi,
            host: bn_abi::ABI_VERSION,
        });
    }

    let target_dir = host_target_dir();
    let file_name = shared_library_file_name(request.archive);
    let mut roots: Vec<PathBuf> = Vec::with_capacity(configured_roots.len() + 1);
    if let Some(home) = native_home
        && let Ok(meta) = std::fs::symlink_metadata(home)
        && !file_checks::is_symlink_or_reparse(&meta)
        && meta.is_dir()
        && let Ok(canonical) = std::fs::canonicalize(home)
    {
        roots.push(canonical);
    }
    if origin == LibraryOrigin::HomeAndConfigured {
        roots.extend(configured_roots.iter().cloned());
    }

    let Some((root, arch_dir, candidate)) =
        find_candidate(&roots, request.archive, &target_dir, &file_name)?
    else {
        let archive = request.archive.to_owned();
        return Err(if origin == LibraryOrigin::HomeOnly {
            LoadRefusal::SandboxOrigin { archive }
        } else {
            LoadRefusal::Missing { archive }
        });
    };

    let prepared = os::verify_and_prepare(&root, &arch_dir, &candidate, request.archive)?;
    verify_preloaded_info(
        prepared.bytes(),
        request.archive,
        &info_symbol,
        request.expected_abi,
        &request.expected_hash,
    )?;

    let library = os::open_library(&candidate, request.archive, prepared)?;
    let info_ptr = library
        .lookup(&info_symbol)
        .ok_or_else(|| LoadRefusal::MissingLibraryInfo {
            archive: request.archive.to_owned(),
            symbol: info_symbol.clone(),
        })?;
    let info = os::read_library_info(info_ptr);
    if info.abi_version != request.expected_abi {
        return Err(LoadRefusal::UnservedAbi {
            archive: request.archive.to_owned(),
            symbol: info_symbol,
            found: info.abi_version,
            expected: request.expected_abi,
            host: bn_abi::ABI_VERSION,
        });
    }
    if info.interface_hash != request.expected_hash {
        return Err(LoadRefusal::InterfaceHashMismatch {
            archive: request.archive.to_owned(),
            symbol: info_symbol,
            found: info.interface_hash,
            expected: request.expected_hash,
        });
    }

    let mut symbols = BTreeMap::new();
    for &symbol in request.required_symbols {
        let ptr = library
            .lookup(symbol)
            .ok_or_else(|| LoadRefusal::MissingSymbol {
                archive: request.archive.to_owned(),
                symbol: symbol.to_owned(),
            })?;
        symbols.insert(symbol.to_owned(), ptr);
    }

    Ok(LoadedProvider {
        archive: request.archive.to_owned(),
        path: candidate,
        symbols,
    })
}

fn find_candidate(
    roots: &[PathBuf],
    archive: &str,
    target_dir: &str,
    file_name: &str,
) -> Result<Option<(PathBuf, PathBuf, PathBuf)>, LoadRefusal> {
    for root in roots {
        let Ok(root_meta) = std::fs::symlink_metadata(root) else {
            continue;
        };
        if file_checks::is_symlink_or_reparse(&root_meta) {
            return Err(LoadRefusal::Symlink {
                archive: archive.to_owned(),
                path: root.clone(),
            });
        }
        if !root_meta.is_dir() {
            continue;
        }
        let arch_dir = root.join(target_dir);
        let arch_meta = match std::fs::symlink_metadata(&arch_dir) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                return Err(LoadRefusal::NotRegularFile {
                    archive: archive.to_owned(),
                    path: arch_dir,
                });
            }
        };
        if file_checks::is_symlink_or_reparse(&arch_meta) {
            return Err(LoadRefusal::Symlink {
                archive: archive.to_owned(),
                path: arch_dir,
            });
        }
        if !arch_meta.is_dir() {
            return Err(LoadRefusal::NotRegularFile {
                archive: archive.to_owned(),
                path: arch_dir,
            });
        }
        let candidate = arch_dir.join(file_name);
        let file_meta = match std::fs::symlink_metadata(&candidate) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                return Err(LoadRefusal::NotRegularFile {
                    archive: archive.to_owned(),
                    path: candidate,
                });
            }
        };
        if file_checks::is_symlink_or_reparse(&file_meta) {
            return Err(LoadRefusal::Symlink {
                archive: archive.to_owned(),
                path: candidate,
            });
        }
        if !file_meta.is_file() {
            return Err(LoadRefusal::NotRegularFile {
                archive: archive.to_owned(),
                path: candidate,
            });
        }
        return Ok(Some((root.clone(), arch_dir, candidate)));
    }
    Ok(None)
}

fn verify_preloaded_info(
    bytes: &[u8],
    archive: &str,
    info_symbol: &str,
    expected_abi: u32,
    expected_hash: &[u8; 32],
) -> Result<(), LoadRefusal> {
    match object_file::probe_shared_library_info(bytes, info_symbol) {
        object_file::BinaryInfoProbe::Found { abi_version, hash } => {
            if abi_version != expected_abi {
                return Err(LoadRefusal::UnservedAbi {
                    archive: archive.to_owned(),
                    symbol: info_symbol.to_owned(),
                    found: abi_version,
                    expected: expected_abi,
                    host: bn_abi::ABI_VERSION,
                });
            }
            if &hash != expected_hash {
                return Err(LoadRefusal::InterfaceHashMismatch {
                    archive: archive.to_owned(),
                    symbol: info_symbol.to_owned(),
                    found: hash,
                    expected: *expected_hash,
                });
            }
            Ok(())
        }
        object_file::BinaryInfoProbe::Missing => Err(LoadRefusal::MissingLibraryInfo {
            archive: archive.to_owned(),
            symbol: info_symbol.to_owned(),
        }),
        object_file::BinaryInfoProbe::UnrecognizedFormat => Ok(()),
    }
}

fn is_valid_archive_name(archive: &str) -> bool {
    !archive.is_empty()
        && archive
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn format_hash(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in hash {
        let _ = write!(hex, "{byte:02x}").ok();
    }
    hex
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
