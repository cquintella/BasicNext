//! The configuration file of the tools (0.7.md, "Tool settings") and what it
//! contributes to the common options; CLI flags override every value.

use std::{
    fs::OpenOptions,
    path::{Path, PathBuf},
};

use bn_core_config::{ConfigDocument, ConfigError, ConfigErrorKind};
use bn_diag::WarningPolicy;

use crate::process_log::LogLevel;

/// Makes the file of `--config` the configuration of the process, for the
/// tools and for the programs it runs. A malformed `--config` selects nothing:
/// the parser of the options reports it.
pub fn select_from_arguments(arguments: &[String]) {
    if let Ok(Some(path)) = config_path_from_arguments(arguments) {
        bn_core_config::select_file(path);
    }
}

/// The file `--config` names, before `--`.
///
/// # Errors
///
/// The option has no value, or is there twice.
pub fn config_path_from_arguments(arguments: &[String]) -> Result<Option<PathBuf>, String> {
    let mut config_path = None;
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--" {
            break;
        }
        if arguments[index] == "--config" {
            let path = arguments
                .get(index + 1)
                .filter(|value| !value.starts_with('-'))
                .ok_or_else(|| "--config expects a file path".to_string())?;
            if config_path.replace(PathBuf::from(path)).is_some() {
                return Err("--config was specified more than once".into());
            }
            index += 1;
        }
        index += 1;
    }
    Ok(config_path)
}

pub(crate) struct ConfiguredSettings {
    pub warning_policy: WarningPolicy,
    pub log_level: LogLevel,
    pub log_file: Option<String>,
    pub no_log: bool,
    pub diagnostics_dir: Option<PathBuf>,
    pub module_paths: Vec<PathBuf>,
    pub clang: Option<String>,
}

pub(crate) fn configured_settings(path: Option<&Path>) -> Result<ConfiguredSettings, String> {
    let settings = path
        .map(read_settings)
        .transpose()
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let directory = path.and_then(Path::parent).unwrap_or_else(|| Path::new(""));
    Ok(ConfiguredSettings {
        warning_policy: WarningPolicy::from_settings(
            settings.warning_default.as_deref(),
            &settings.warning_levels,
        )?,
        log_level: settings
            .log_level
            .as_deref()
            .map_or(Ok(LogLevel::Info), LogLevel::parse)?,
        log_file: settings.log_file,
        no_log: settings.log_enabled == Some(false),
        // An absolute path replaces the directory it is joined to.
        diagnostics_dir: settings.diagnostics_dir.map(|dir| directory.join(dir)),
        module_paths: settings
            .module_path
            .iter()
            .map(|entry| directory.join(entry))
            .collect(),
        clang: settings.clang,
    })
}

fn read_settings(path: &Path) -> Result<bn_core_config::ToolSettings, ConfigError> {
    let invalid = |kind| ConfigError::new(path.to_owned(), kind);
    let mut options = OpenOptions::new();
    options.read(true);
    // Opening a FIFO would wait for its writer; the kind of the open file, not
    // of its path, then refuses it.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options
        .open(path)
        .ok()
        .filter(|file| file.metadata().is_ok_and(|metadata| metadata.is_file()))
        .ok_or_else(|| invalid(ConfigErrorKind::Read))?;
    ConfigDocument::read(file)
        .and_then(|document| document.tool_settings())
        .map_err(invalid)
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
