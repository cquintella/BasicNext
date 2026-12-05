//! `config.toml` discovery and the settings it contributes to the common
//! options. Precedence: `--config <file>`, then `./config.toml`, then
//! `config.toml` beside the executable; CLI flags override every value.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use bn_diag::WarningPolicy;

use crate::process_log::LogLevel;

pub(crate) fn config_path_from_arguments(arguments: &[String]) -> Result<Option<PathBuf>, String> {
    config_path_from_context(
        arguments,
        env::current_dir().ok().as_deref(),
        env::current_exe().ok().as_deref(),
    )
}

fn config_path_from_context(
    arguments: &[String],
    working_directory: Option<&Path>,
    executable: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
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
    Ok(config_path.or_else(|| {
        let working_directory_config = working_directory?.join("config.toml");
        if working_directory_config.exists() {
            return Some(working_directory_config);
        }
        let executable_config = executable?.parent()?.join("config.toml");
        executable_config.exists().then_some(executable_config)
    }))
}

pub(crate) struct ConfiguredSettings {
    pub warning_policy: WarningPolicy,
    pub log_level: LogLevel,
    pub log_file: Option<String>,
    pub no_log: bool,
    pub diagnostics_dir: Option<PathBuf>,
    pub module_paths: Vec<PathBuf>,
}

pub(crate) fn configured_settings(path: Option<&Path>) -> Result<ConfiguredSettings, String> {
    let Some(path) = path else {
        return Ok(ConfiguredSettings {
            warning_policy: WarningPolicy::default(),
            log_level: LogLevel::Info,
            log_file: None,
            no_log: false,
            diagnostics_dir: None,
            module_paths: Vec::new(),
        });
    };
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let warning_policy = WarningPolicy::from_config(&text)?;
    let diagnostics_dir = bn_diag::diagnostic_directory_from_config(&text, path)?;
    let module_paths = parse_module_paths(&text, path)?;
    let mut section = "";
    let mut log_level = LogLevel::Info;
    let mut log_file = None;
    let mut no_log = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if section != "logging" {
            continue;
        }
        let value = value.trim().trim_matches('"');
        match key.trim() {
            "level" => log_level = LogLevel::parse(value)?,
            "file" => log_file = Some(value.to_string()),
            "enabled" => {
                no_log = match value {
                    "true" => false,
                    "false" => true,
                    _ => {
                        return Err(format!(
                            "logging.enabled expects true or false (got {value})"
                        ));
                    }
                };
            }
            _ => {}
        }
    }
    Ok(ConfiguredSettings {
        warning_policy,
        log_level,
        log_file,
        no_log,
        diagnostics_dir,
        module_paths,
    })
}

/// The `config.toml` key listing import search directories (BDFL decision, 2026-11-30).
const MODULE_PATH_KEY: &str = "module_path";
/// The spelling `module_path` replaced; it is refused with the new name.
const LEGACY_MODULE_PATH_KEY: &str = "module-path";

fn parse_module_paths(text: &str, config_path: &Path) -> Result<Vec<PathBuf>, String> {
    let Some(value) = collect_module_path_value(text)? else {
        return Ok(Vec::new());
    };
    let value = value.trim();
    if !(value.starts_with('[') && value.ends_with(']')) {
        return Err(bn_catalog::fill(
            "cli",
            "config.module_path.array",
            &[("key", &MODULE_PATH_KEY)],
        ));
    }
    split_module_path_array(&value[1..value.len() - 1], config_path)
}

fn collect_module_path_value(text: &str) -> Result<Option<String>, String> {
    let mut value = None;
    let mut seen = false;
    let mut section = String::new();
    let mut collecting = false;
    for raw in text.lines() {
        let line = strip_toml_comment(raw);
        let trimmed = line.trim();
        if !collecting && trimmed.starts_with('[') {
            section = trimmed.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        if !collecting && trimmed.starts_with(LEGACY_MODULE_PATH_KEY) {
            return Err(bn_catalog::fill(
                "cli",
                "config.module_path.legacy",
                &[
                    ("legacy", &LEGACY_MODULE_PATH_KEY),
                    ("key", &MODULE_PATH_KEY),
                ],
            ));
        }
        if !collecting && trimmed.starts_with(MODULE_PATH_KEY) {
            if !section.is_empty() {
                return Err(bn_catalog::fill(
                    "cli",
                    "config.module_path.top_level",
                    &[("key", &MODULE_PATH_KEY)],
                ));
            }
            let Some((key, rhs)) = trimmed.split_once('=') else {
                return Err(bn_catalog::fill(
                    "cli",
                    "config.module_path.array",
                    &[("key", &MODULE_PATH_KEY)],
                ));
            };
            if key.trim() != MODULE_PATH_KEY || seen {
                return Err(bn_catalog::fill(
                    "cli",
                    "config.module_path.once",
                    &[("key", &MODULE_PATH_KEY)],
                ));
            }
            seen = true;
            collecting = true;
            value = Some(rhs.trim().to_string());
        } else if collecting {
            let buffer = value.as_mut().expect("value initialized");
            buffer.push('\n');
            buffer.push_str(&line);
        } else {
            continue;
        }
        if collecting && bracket_depth(value.as_deref().unwrap_or_default()) == 0 {
            collecting = false;
        }
    }
    Ok(value)
}

fn bracket_depth(text: &str) -> i32 {
    let mut quote = false;
    let mut escaped = false;
    let mut depth = 0_i32;
    for ch in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quote = !quote;
        }
        if !quote {
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
            }
        }
    }
    depth
}

fn split_module_path_array(inner: &str, config_path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let mut item = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            item.push(match ch {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
            escaped = false;
            continue;
        }
        if ch == '\\' && quoted {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            item.push(ch);
            continue;
        }
        if ch == ',' && !quoted {
            paths.push(parse_module_path_item(&item, config_path)?);
            item.clear();
        } else {
            item.push(ch);
        }
    }
    if !item.trim().is_empty() {
        paths.push(parse_module_path_item(&item, config_path)?);
    }
    Ok(paths)
}

fn strip_toml_comment(line: &str) -> String {
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quoted {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
        }
        if ch == '#' && !quoted {
            return line[..index].to_string();
        }
    }
    line.to_string()
}

fn parse_module_path_item(item: &str, config_path: &Path) -> Result<PathBuf, String> {
    let item = item.trim();
    let Some(path) = item.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return Err(bn_catalog::fill(
            "cli",
            "config.module_path.quoted",
            &[("key", &MODULE_PATH_KEY)],
        ));
    };
    let path = PathBuf::from(path);
    Ok(if path.is_absolute() {
        path
    } else {
        config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(path)
    })
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
