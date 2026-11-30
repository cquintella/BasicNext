//! Startup configuration discovery shared by the interpreter and native runtime.

use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use super::{Anchor, FsPolicy, RegistryError};
use toml_edit::TableLike;

const CONFIG_SELECTOR: &str = "BN_HOST_CONFIG";
const DEFAULT_CONFIG_PATH: &str = "bnconfig.toml";
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

const FILESYSTEM_MODE: &str = "host.filesystem.mode";
const EXEC_MODE: &str = "host.exec.mode";
const EXEC_CAPTURE: &str = "host.exec.capture_limit_bytes";
const EXEC_TIMEOUT: &str = "host.exec.timeout_ms";
const ENV_MODE: &str = "host.env.mode";
const NET_MODE: &str = "host.net.mode";
const REGISTRY: &str = "registry";
const REGISTRY_WRITE: &str = "host.registry.write";
const REGISTRY_LOCK_SUFFIX: &str = ".bn-registry.lock";
static TRANSACTIONS: AtomicU64 = AtomicU64::new(0);

const LEGACY_POLICIES: [(&str, &str); 6] = [
    ("BN_FS_POLICY", FILESYSTEM_MODE),
    ("BN_EXEC_POLICY", EXEC_MODE),
    ("BN_EXEC_CAPTURE_LIMIT", EXEC_CAPTURE),
    ("BN_EXEC_TIMEOUT_MS", EXEC_TIMEOUT),
    ("BN_ENV_POLICY", ENV_MODE),
    ("BN_NET_POLICY", NET_MODE),
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FilesystemMode {
    #[default]
    Allow,
    ReadOnly,
    Deny,
}

#[derive(Default)]
pub(super) struct HostConfig {
    pub(super) filesystem: FilesystemMode,
    pub(super) exec_denied: bool,
    pub(super) env_denied: bool,
    pub(super) net_denied: bool,
    pub(super) exec_capture_bytes: Option<u64>,
    pub(super) exec_timeout_ms: Option<u64>,
    pub(super) registry_write: RegistryWrite,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum RegistryWrite {
    #[default]
    Disabled,
    Enabled,
}

/// A selected HOST configuration that could not be loaded.
#[derive(Debug)]
pub struct ConfigError {
    path: PathBuf,
    kind: ConfigErrorKind,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ConfigErrorKind {
    Read,
    Size,
    Syntax,
    Field(&'static str),
    Legacy(&'static str, &'static str),
}

impl std::fmt::Display for ConfigError {
    #[expect(
        clippy::unnecessary_debug_formatting,
        reason = "escape control characters in an operator-supplied path"
    )]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match self.kind {
            ConfigErrorKind::Read => bn_catalog::text("config", "host_config.read").to_owned(),
            ConfigErrorKind::Size => bn_catalog::text("config", "host_config.size").to_owned(),
            ConfigErrorKind::Syntax => bn_catalog::text("config", "host_config.syntax").to_owned(),
            ConfigErrorKind::Field(key) => {
                bn_catalog::fill("config", "host_config.field", &[("key", &key)])
            }
            ConfigErrorKind::Legacy(input, replacement) => {
                let message = bn_catalog::fill(
                    "config",
                    "host_config.legacy",
                    &[("input", &input), ("replacement", &replacement)],
                );
                return formatter.write_str(&message);
            }
        };
        let path = format!("{:?}", self.path);
        let message = bn_catalog::fill(
            "config",
            "host_config.invalid",
            &[("path", &path), ("reason", &reason)],
        );
        formatter.write_str(&message)
    }
}

impl std::error::Error for ConfigError {}

/// Loads and validates the startup configuration selected by the process environment.
///
/// # Errors
///
/// Returns a configuration error if the selected input cannot be read as
/// bounded, regular UTF-8 TOML.
pub(super) fn load_startup() -> Result<(HostConfig, Option<PathBuf>, bool), ConfigError> {
    let explicit = env::var_os(CONFIG_SELECTOR).filter(|value| !value.is_empty());
    let path = explicit
        .as_deref()
        .map_or_else(|| Path::new(DEFAULT_CONFIG_PATH), Path::new);
    let invalid = |kind| ConfigError {
        path: path.to_owned(),
        kind,
    };
    for (input, replacement) in LEGACY_POLICIES {
        if env::var_os(input).is_some_and(|value| !value.is_empty()) {
            return Err(invalid(ConfigErrorKind::Legacy(input, replacement)));
        }
    }
    // The config belongs to the host. User code cannot read it through this
    // path, and its HOST.FileSystem policy takes effect after startup.
    let file = match FsPolicy::unrestricted().open_regular(path) {
        Ok(file) => file,
        Err(error)
            if explicit.is_none()
                && error.kind() == io::ErrorKind::NotFound
                && fs::symlink_metadata(path).is_err_and(|metadata_error| {
                    metadata_error.kind() == io::ErrorKind::NotFound
                }) =>
        {
            return Ok((HostConfig::default(), None, false));
        }
        Err(_) => return Err(invalid(ConfigErrorKind::Read)),
    };
    let document = read_document(file).map_err(invalid)?;
    let config = parse_settings(document.as_table()).map_err(invalid)?;
    let path = std::path::absolute(path).map_err(|_| invalid(ConfigErrorKind::Read))?;
    Ok((config, Some(path), explicit.is_some()))
}

fn read_document(file: fs::File) -> Result<toml_edit::Document<String>, ConfigErrorKind> {
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ConfigErrorKind::Read)?;
    if u64::try_from(bytes.len()).is_ok_and(|length| length > MAX_CONFIG_BYTES) {
        return Err(ConfigErrorKind::Size);
    }
    let text = String::from_utf8(bytes).map_err(|_| ConfigErrorKind::Syntax)?;
    toml_edit::Document::parse(text).map_err(|_| ConfigErrorKind::Syntax)
}

pub(super) fn get(path: Option<&Path>, key: &str) -> Result<String, RegistryError> {
    if key.is_empty() {
        return Err(RegistryError::InvalidKey);
    }
    let path = path.ok_or(RegistryError::NotFound)?;
    let file = FsPolicy::unrestricted()
        .open_regular(path)
        .map_err(|_| RegistryError::Io)?;
    let document = read_document(file).map_err(|_| RegistryError::Io)?;
    let entries = registry(document.as_table()).map_err(|_| RegistryError::Io)?;
    entries
        .and_then(|entries| entries.get(key))
        .and_then(toml_edit::Item::as_str)
        .map(str::to_owned)
        .ok_or(RegistryError::NotFound)
}

pub(super) fn set(
    filesystem: &FsPolicy,
    path: &Path,
    key: &str,
    value: &str,
) -> Result<(), RegistryError> {
    let write_error = |error: io::Error| match error.kind() {
        io::ErrorKind::PermissionDenied => RegistryError::PolicyDenied,
        _ => RegistryError::Io,
    };
    if u64::try_from(key.len().saturating_add(value.len()))
        .is_ok_and(|size| size > MAX_CONFIG_BYTES)
    {
        return Err(RegistryError::Io);
    }
    let resolved = fs::canonicalize(path).map_err(write_error)?;
    let target = filesystem.anchor(&resolved, true).map_err(write_error)?;
    let mut lock_name = resolved
        .file_name()
        .ok_or(RegistryError::Io)?
        .to_os_string();
    lock_name.push(REGISTRY_LOCK_SUFFIX);
    let lock_entry = target.sibling(&lock_name).map_err(write_error)?;
    let lock = match lock_entry.create_private_file() {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => lock_entry.open_lock_file(),
        Err(error) => Err(error),
    }
    .map_err(write_error)?;
    // Keep this name and lock stable across replacements of the config inode.
    lock.lock().map_err(write_error)?;

    let input = target.open_read().map_err(write_error)?;
    let metadata = input.metadata().map_err(write_error)?;
    if !metadata.is_file() {
        return Err(RegistryError::Io);
    }
    let document = read_document(input).map_err(|_| RegistryError::Io)?;
    let settings = parse_settings(document.as_table()).map_err(|_| RegistryError::Io)?;
    if settings.registry_write != RegistryWrite::Enabled {
        return Err(RegistryError::PolicyDenied);
    }
    let mut document = document.into_mut();
    let root = document.as_table_mut();
    if !root.contains_key(REGISTRY) {
        root.insert(REGISTRY, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    let entries = root
        .get_mut(REGISTRY)
        .and_then(toml_edit::Item::as_table_like_mut)
        .ok_or(RegistryError::Io)?;
    let mut next = toml_edit::Value::from(value);
    if let Some(previous) = entries.get(key).and_then(toml_edit::Item::as_value) {
        *next.decor_mut() = previous.decor().clone();
    }
    entries.insert(key, toml_edit::Item::Value(next));
    let updated = document.to_string();
    if u64::try_from(updated.len()).is_ok_and(|size| size > MAX_CONFIG_BYTES) {
        return Err(RegistryError::Io);
    }
    replace_document(&target, updated.as_bytes(), metadata.permissions()).map_err(write_error)
}

fn replace_document(target: &Anchor, bytes: &[u8], permissions: fs::Permissions) -> io::Result<()> {
    let transaction = TRANSACTIONS.fetch_add(1, Ordering::Relaxed);
    let name = format!(".bn-registry-{}-{transaction}.tmp", std::process::id());
    let temporary = target.sibling(OsStr::new(&name))?;
    let mut output = temporary.create_private_file()?;
    let result = (|| {
        output.write_all(bytes)?;
        output.set_permissions(permissions)?;
        output.sync_all()
    })();
    drop(output);
    let result = result.and_then(|()| temporary.rename_to(target));
    if result.is_err() {
        temporary.remove_temporary_file();
    }
    result
}

pub(super) fn parse_settings(root: &dyn TableLike) -> Result<HostConfig, ConfigErrorKind> {
    registry(root)?;
    let Some(host) = table(root, "host", "host")? else {
        return Ok(HostConfig::default());
    };
    let filesystem = table(host, "filesystem", "host.filesystem")?;
    let filesystem = match mode(filesystem, FILESYSTEM_MODE)? {
        None | Some("allow") => FilesystemMode::Allow,
        Some("read-only") => FilesystemMode::ReadOnly,
        Some("deny") => FilesystemMode::Deny,
        Some(_) => return Err(ConfigErrorKind::Field(FILESYSTEM_MODE)),
    };
    let exec = table(host, "exec", "host.exec")?;
    let registry_write = table(host, REGISTRY, "host.registry")?
        .and_then(|table| table.get("write"))
        .map(|item| item.as_bool().ok_or(ConfigErrorKind::Field(REGISTRY_WRITE)))
        .transpose()?;
    Ok(HostConfig {
        filesystem,
        exec_denied: denied(exec, EXEC_MODE)?,
        env_denied: denied(table(host, "env", "host.env")?, ENV_MODE)?,
        net_denied: denied(table(host, "net", "host.net")?, NET_MODE)?,
        exec_capture_bytes: nonnegative(exec, "capture_limit_bytes", EXEC_CAPTURE)?,
        exec_timeout_ms: nonnegative(exec, "timeout_ms", EXEC_TIMEOUT)?,
        registry_write: match registry_write {
            Some(true) => RegistryWrite::Enabled,
            _ => RegistryWrite::Disabled,
        },
    })
}

fn registry(root: &dyn TableLike) -> Result<Option<&dyn TableLike>, ConfigErrorKind> {
    let entries = table(root, REGISTRY, REGISTRY)?;
    if entries.is_some_and(|entries| {
        entries
            .iter()
            .any(|(key, value)| key.is_empty() || value.as_str().is_none())
    }) {
        return Err(ConfigErrorKind::Field(REGISTRY));
    }
    Ok(entries)
}

fn table<'a>(
    parent: &'a dyn TableLike,
    name: &str,
    key: &'static str,
) -> Result<Option<&'a dyn TableLike>, ConfigErrorKind> {
    parent
        .get(name)
        .map(|item| item.as_table_like().ok_or(ConfigErrorKind::Field(key)))
        .transpose()
}

fn mode<'a>(
    table: Option<&'a dyn TableLike>,
    key: &'static str,
) -> Result<Option<&'a str>, ConfigErrorKind> {
    table
        .and_then(|table| table.get("mode"))
        .map(|item| item.as_str().ok_or(ConfigErrorKind::Field(key)))
        .transpose()
}

fn denied(table: Option<&dyn TableLike>, key: &'static str) -> Result<bool, ConfigErrorKind> {
    match mode(table, key)? {
        None | Some("allow") => Ok(false),
        Some("deny") => Ok(true),
        Some(_) => Err(ConfigErrorKind::Field(key)),
    }
}

fn nonnegative(
    table: Option<&dyn TableLike>,
    name: &str,
    key: &'static str,
) -> Result<Option<u64>, ConfigErrorKind> {
    table
        .and_then(|table| table.get(name))
        .map(|item| {
            item.as_integer()
                .and_then(|value| u64::try_from(value).ok())
                .ok_or(ConfigErrorKind::Field(key))
        })
        .transpose()
}
