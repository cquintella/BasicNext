//! HOST runtime configuration core shared by the interpreter and the native
//! runtime: the bounded TOML document, its startup settings and the string
//! registry. Safe Rust with no file system, environment or policy access; the
//! adapter opens, locks and replaces the file under its own policy.

mod library_dirs;
mod tool;

pub use library_dirs::LibraryDirectories;
pub use tool::ToolSettings;

use std::{io::Read, path::PathBuf};

use toml_edit::TableLike;

/// The largest configuration document read or written, in bytes.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Setting keys, as named in diagnostics and legacy-input replacements.
pub const FILESYSTEM_MODE: &str = "host.filesystem.mode";
pub const EXEC_MODE: &str = "host.exec.mode";
pub const EXEC_CAPTURE: &str = "host.exec.capture_limit_bytes";
pub const EXEC_TIMEOUT: &str = "host.exec.timeout_ms";
pub const ENV_MODE: &str = "host.env.mode";
pub const NET_MODE: &str = "host.net.mode";
pub const KEYBOARD_MODE: &str = "host.keyboard.mode";
pub const NATIVE_ROOTS: &str = "host.libraries.native_roots";
pub const FFI_PATHS: &str = "host.libraries.ffi_paths";
/// The stack of `Start` and of each task, in bytes (0.7.md, "Program stack").
pub const PROGRAM_STACK: &str = "program.stack_bytes";
pub const DEFAULT_PROGRAM_STACK_BYTES: usize = 64 * 1024 * 1024;
const PROGRAM_STACK_BYTES: std::ops::RangeInclusive<usize> = 1024 * 1024..=1024 * 1024 * 1024;
const LIBRARIES: &str = "libraries";
const LIBRARIES_KEY: &str = "host.libraries";
const REGISTRY: &str = "registry";
const REGISTRY_WRITE: &str = "host.registry.write";

/// The startup HOST.FileSystem restriction.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FilesystemMode {
    #[default]
    Allow,
    ReadOnly,
    Deny,
}

/// Whether the configuration permits `HOST.Config.Set`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RegistryWrite {
    #[default]
    Disabled,
    Enabled,
}

/// Whether a binary allow/deny HOST capability is permitted at startup.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CapabilityMode {
    #[default]
    Allow,
    Deny,
}

impl CapabilityMode {
    const fn from_denied(denied: bool) -> Self {
        if denied { Self::Deny } else { Self::Allow }
    }

    /// Whether the startup configuration denies the capability.
    #[must_use]
    pub const fn is_denied(self) -> bool {
        matches!(self, Self::Deny)
    }
}

/// Validated startup settings; an omitted setting keeps the runtime baseline.
#[derive(Debug)]
pub struct HostConfig {
    pub program_stack_bytes: usize,
    pub filesystem: FilesystemMode,
    pub exec: CapabilityMode,
    pub env: CapabilityMode,
    pub net: CapabilityMode,
    pub keyboard: CapabilityMode,
    pub exec_capture_bytes: Option<u64>,
    pub exec_timeout_ms: Option<u64>,
    pub registry_write: RegistryWrite,
    pub native_roots: Vec<String>,
    pub ffi_paths: Vec<String>,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            program_stack_bytes: DEFAULT_PROGRAM_STACK_BYTES,
            filesystem: FilesystemMode::default(),
            exec: CapabilityMode::default(),
            env: CapabilityMode::default(),
            net: CapabilityMode::default(),
            keyboard: CapabilityMode::default(),
            exec_capture_bytes: None,
            exec_timeout_ms: None,
            registry_write: RegistryWrite::default(),
            native_roots: Vec::new(),
            ffi_paths: Vec::new(),
        }
    }
}

/// The file of `--config`, which prevails over `BN_HOST_CONFIG`.
static OPTION_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Selects `path` for the whole process, as `--config` does. The first call
/// decides: a tool makes it once, before it starts a thread.
pub fn select_file(path: PathBuf) {
    OPTION_FILE.get_or_init(|| path);
}

/// The configuration file in use: that of `--config`, or else the one a
/// nonempty `BN_HOST_CONFIG` names. No directory is searched.
#[must_use]
pub fn selected_file() -> Option<PathBuf> {
    OPTION_FILE.get().cloned().or_else(|| {
        std::env::var_os(bn_catalog::text("config", "host_config.selector"))
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    })
}

/// Why a configuration document was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigErrorKind {
    Read,
    Size,
    Syntax,
    Field(&'static str),
    /// A nonempty legacy input and the setting that replaces it.
    Legacy(&'static str, &'static str),
    /// A key without meaning in the table named.
    Unknown(&'static str),
    /// A key that must come before every table.
    TopLevel(&'static str),
}

/// A selected configuration that could not be loaded.
#[derive(Debug)]
pub struct ConfigError {
    path: PathBuf,
    kind: ConfigErrorKind,
}

impl ConfigError {
    #[must_use]
    pub const fn new(path: PathBuf, kind: ConfigErrorKind) -> Self {
        Self { path, kind }
    }

    #[must_use]
    pub const fn kind(&self) -> ConfigErrorKind {
        self.kind
    }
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
            ConfigErrorKind::Unknown(table) => {
                bn_catalog::fill("config", "host_config.unknown", &[("key", &table)])
            }
            ConfigErrorKind::TopLevel(key) => {
                bn_catalog::fill("config", "host_config.top_level", &[("key", &key)])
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

/// A configuration document read within [`MAX_CONFIG_BYTES`], comments and
/// layout preserved for an update.
#[derive(Debug)]
pub struct ConfigDocument {
    document: toml_edit::Document<String>,
}

impl ConfigDocument {
    /// Reads at most [`MAX_CONFIG_BYTES`] of UTF-8 TOML.
    ///
    /// # Errors
    ///
    /// `Read` when the input fails, `Size` past the bound, `Syntax` for
    /// anything but UTF-8 TOML.
    pub fn read(input: impl Read) -> Result<Self, ConfigErrorKind> {
        let mut bytes = Vec::new();
        input
            .take(MAX_CONFIG_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ConfigErrorKind::Read)?;
        if exceeds_bound(bytes.len()) {
            return Err(ConfigErrorKind::Size);
        }
        let text = String::from_utf8(bytes).map_err(|_| ConfigErrorKind::Syntax)?;
        let document = toml_edit::Document::parse(text).map_err(|_| ConfigErrorKind::Syntax)?;
        Ok(Self { document })
    }

    /// Validates the startup settings and the registry shape.
    ///
    /// # Errors
    ///
    /// `Field` names the first setting of the wrong type or value.
    pub fn settings(&self) -> Result<HostConfig, ConfigErrorKind> {
        let root = self.document.as_table();
        registry(root)?;
        let program_stack_bytes = program_stack(table(root, "program", "program")?)?;
        let Some(host) = table(root, "host", "host")? else {
            return Ok(HostConfig {
                program_stack_bytes,
                ..HostConfig::default()
            });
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
        let libraries = table(host, LIBRARIES, LIBRARIES_KEY)?;
        Ok(HostConfig {
            program_stack_bytes,
            filesystem,
            exec: CapabilityMode::from_denied(denied(exec, EXEC_MODE)?),
            env: CapabilityMode::from_denied(denied(table(host, "env", "host.env")?, ENV_MODE)?),
            net: CapabilityMode::from_denied(denied(table(host, "net", "host.net")?, NET_MODE)?),
            keyboard: CapabilityMode::from_denied(denied(
                table(host, "keyboard", "host.keyboard")?,
                KEYBOARD_MODE,
            )?),
            exec_capture_bytes: nonnegative(exec, "capture_limit_bytes", EXEC_CAPTURE)?,
            exec_timeout_ms: nonnegative(exec, "timeout_ms", EXEC_TIMEOUT)?,
            registry_write: match registry_write {
                Some(true) => RegistryWrite::Enabled,
                _ => RegistryWrite::Disabled,
            },
            native_roots: directories(libraries, "native_roots", NATIVE_ROOTS)?,
            ffi_paths: directories(libraries, "ffi_paths", FFI_PATHS)?,
        })
    }

    /// The committed string under `key`, if the registry holds one.
    ///
    /// # Errors
    ///
    /// `Field` when the registry is not a table of strings.
    pub fn registry_value(&self, key: &str) -> Result<Option<String>, ConfigErrorKind> {
        Ok(registry(self.document.as_table())?
            .and_then(|entries| entries.get(key))
            .and_then(toml_edit::Item::as_str)
            .map(str::to_owned))
    }

    /// The document text with `key` set to `value`, keeping the previous
    /// value's comments and every other line.
    ///
    /// # Errors
    ///
    /// `Size` when the update passes [`MAX_CONFIG_BYTES`]; `Field` when the
    /// registry is not a table.
    pub fn with_registry_value(self, key: &str, value: &str) -> Result<String, ConfigErrorKind> {
        if !registry_entry_fits(key, value) {
            return Err(ConfigErrorKind::Size);
        }
        let mut document = self.document.into_mut();
        let root = document.as_table_mut();
        if !root.contains_key(REGISTRY) {
            root.insert(REGISTRY, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        let entries = root
            .get_mut(REGISTRY)
            .and_then(toml_edit::Item::as_table_like_mut)
            .ok_or(ConfigErrorKind::Field(REGISTRY))?;
        let mut next = toml_edit::Value::from(value);
        if let Some(previous) = entries.get(key).and_then(toml_edit::Item::as_value) {
            *next.decor_mut() = previous.decor().clone();
        }
        entries.insert(key, toml_edit::Item::Value(next));
        let updated = document.to_string();
        if exceeds_bound(updated.len()) {
            return Err(ConfigErrorKind::Size);
        }
        Ok(updated)
    }
}

fn exceeds_bound(length: usize) -> bool {
    !u64::try_from(length).is_ok_and(|length| length <= MAX_CONFIG_BYTES)
}

/// Whether a registry entry of this key and value can fit in a document.
#[must_use]
pub fn registry_entry_fits(key: &str, value: &str) -> bool {
    !exceeds_bound(key.len().saturating_add(value.len()))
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

fn program_stack(program: Option<&dyn TableLike>) -> Result<usize, ConfigErrorKind> {
    let Some(bytes) = nonnegative(program, "stack_bytes", PROGRAM_STACK)? else {
        return Ok(DEFAULT_PROGRAM_STACK_BYTES);
    };
    usize::try_from(bytes)
        .ok()
        .filter(|bytes| PROGRAM_STACK_BYTES.contains(bytes))
        .ok_or(ConfigErrorKind::Field(PROGRAM_STACK))
}

/// The nonempty strings of the array under `name`; `key` names it in an error.
fn directories(
    table: Option<&dyn TableLike>,
    name: &str,
    key: &'static str,
) -> Result<Vec<String>, ConfigErrorKind> {
    let Some(item) = table.and_then(|table| table.get(name)) else {
        return Ok(Vec::new());
    };
    let array = item.as_array().ok_or(ConfigErrorKind::Field(key))?;
    let mut entries = Vec::with_capacity(array.len());
    for element in array {
        let entry = element
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or(ConfigErrorKind::Field(key))?;
        entries.push(entry.to_owned());
    }
    Ok(entries)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
