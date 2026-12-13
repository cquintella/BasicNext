//! The artifact dependency rules: `bnc` and the default runtime archive
//! (`bn_rt`) never depend on a BN* library stack or an async web runtime,
//! and no BN* library crate sits in `crates/`.
//!
//! Each check reads one tree (its manifests, lock and `crates/` directory)
//! and returns the rejections, each naming its rule and the offending
//! component; a tree it cannot read (a failing `cargo tree`) is an error,
//! never an empty result.

use std::{fs, io, path::Path, process::Command};

pub const BNC_RULE: &str = "DEPS-BNC-WEB";
pub const RUNTIME_RULE: &str = "DEPS-RUNTIME-WEB";

const FORBIDDEN_PACKAGES: &[&str] = &[
    "tokio",
    "hyper",
    "rustls",
    "rusqlite",
    "libsqlite3-sys",
    "libffi",
    "libffi-sys",
    "libloading",
    "aes-gcm",
    "argon2",
    "chacha20poly1305",
    "ed25519-dalek",
    "p256",
    "ml-kem",
    "ml-dsa",
    "bn_core_dispatch",
    "bn_core_json",
    "bn_core_log",
    "bn_core_math",
    "bn_core_sqlite",
    "bn_web",
];

/// Library crates that must live in `libraries/`, never in `crates/`.
const FORBIDDEN_CRATES_IN_CORE_DIR: &[&str] = &[
    "bn_core_dispatch",
    "bn_core_json",
    "bn_core_log",
    "bn_core_math",
    "bn_core_sqlite",
    "bn_web",
];
const LIBRARY_CRATE_PREFIX: &str = "bn_lib_";
/// The runtime archive also stays free of a JSON stack.
const RUNTIME_ONLY_FORBIDDEN: &str = "serde_json";

/// One rejection: the rule and the offending component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyRejection {
    pub rule: &'static str,
    pub component: String,
}

/// The dependency rules of one tree.
pub struct DependencyRules<'root> {
    root: &'root Path,
}

impl<'root> DependencyRules<'root> {
    pub fn new(root: &'root Path) -> Self {
        Self { root }
    }

    /// `bnc`: no library crate in `crates/`, no forbidden package in its tree.
    pub fn bnc(&self) -> io::Result<Vec<DependencyRejection>> {
        let mut rejections = Vec::new();
        for entry in fs::read_dir(self.root.join("crates"))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.starts_with(LIBRARY_CRATE_PREFIX)
                || FORBIDDEN_CRATES_IN_CORE_DIR.contains(&name.as_str())
            {
                rejections.push(DependencyRejection {
                    rule: BNC_RULE,
                    component: format!("crates/{name}"),
                });
            }
        }
        for package in self.packages("bnc")? {
            if FORBIDDEN_PACKAGES.contains(&package.as_str()) {
                rejections.push(DependencyRejection {
                    rule: BNC_RULE,
                    component: package,
                });
            }
        }
        Ok(rejections)
    }

    /// `bn_rt`: no forbidden package and no JSON stack in its tree.
    pub fn runtime(&self) -> io::Result<Vec<DependencyRejection>> {
        Ok(self
            .packages("bn_rt")?
            .into_iter()
            .filter(|package| {
                package == RUNTIME_ONLY_FORBIDDEN || FORBIDDEN_PACKAGES.contains(&package.as_str())
            })
            .map(|component| DependencyRejection {
                rule: RUNTIME_RULE,
                component,
            })
            .collect())
    }

    /// Package names in the dependency tree of `package`, from the tree's
    /// own manifest and lock (`--locked`: the lock is never rewritten).
    fn packages(&self, package: &str) -> io::Result<Vec<String>> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(self.root)
            .args([
                "tree",
                "--locked",
                "--offline",
                "-p",
                package,
                "--prefix",
                "none",
                "--format",
                "{p}",
            ])
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "cargo tree -p {package} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let mut names: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_owned)
            .collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("cargo tree -p {package} listed nothing"),
            ));
        }
        Ok(names)
    }
}
