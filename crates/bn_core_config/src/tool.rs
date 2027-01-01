// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The settings `bni` and `bnc` read from the configuration file (0.7.md,
//! "Tool settings"): types and names are checked here, and each tool gives
//! the values their meaning.

use toml_edit::{Item, TableLike};

use crate::{ConfigDocument, ConfigErrorKind, REGISTRY, directories, table};

const MODULE_PATH: &str = "module_path";
/// The spelling `module_path` replaced; it is refused with the new name.
const LEGACY_MODULE_PATH: &str = "module-path";
const TOOLCHAIN: &str = "toolchain";
const CLANG: &str = "toolchain.clang";
const LOGGING: &str = "logging";
const WARNINGS: &str = "warnings";
const WARNING_LEVELS: &str = "warnings.levels";
const DIAGNOSTICS: &str = "diagnostics";

/// The tool settings a file holds; one it omits is `None` or empty.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct ToolSettings {
    pub clang: Option<String>,
    pub log_level: Option<String>,
    pub log_file: Option<String>,
    pub log_enabled: Option<bool>,
    pub warning_default: Option<String>,
    /// Diagnostic code and level, in the order of the file.
    pub warning_levels: Vec<(String, String)>,
    pub diagnostics_dir: Option<String>,
    pub module_path: Vec<String>,
}

impl ConfigDocument {
    /// Reads the settings of the tools; those of `HOST` are not examined.
    ///
    /// # Errors
    ///
    /// `Field` names a setting of the wrong type, `Unknown` the table of a key
    /// that has no meaning, `TopLevel` a `module_path` inside a table, and
    /// `Legacy` the former spelling of that key.
    pub fn tool_settings(&self) -> Result<ToolSettings, ConfigErrorKind> {
        let root = self.document.as_table();
        if root.contains_key(LEGACY_MODULE_PATH) {
            return Err(ConfigErrorKind::Legacy(LEGACY_MODULE_PATH, MODULE_PATH));
        }
        // The keys of the registry belong to the program.
        if (root.iter()).any(|(name, item)| name != REGISTRY && holds_module_path(item)) {
            return Err(ConfigErrorKind::TopLevel(MODULE_PATH));
        }
        let toolchain = table(root, TOOLCHAIN, TOOLCHAIN)?;
        let logging = table(root, LOGGING, LOGGING)?;
        let warnings = table(root, WARNINGS, WARNINGS)?;
        let diagnostics = table(root, DIAGNOSTICS, DIAGNOSTICS)?;
        only(warnings, &["default", "levels"], WARNINGS)?;
        only(diagnostics, &["dir"], DIAGNOSTICS)?;
        let mut warning_levels = Vec::new();
        if let Some(warnings) = warnings
            && let Some(levels) = table(warnings, "levels", WARNING_LEVELS)?
        {
            for (code, level) in levels.iter() {
                let level = level
                    .as_str()
                    .ok_or(ConfigErrorKind::Field(WARNING_LEVELS))?;
                warning_levels.push((code.to_owned(), level.to_owned()));
            }
        }
        Ok(ToolSettings {
            clang: text(toolchain, "clang", CLANG)?,
            log_level: text(logging, "level", "logging.level")?,
            log_file: text(logging, "file", "logging.file")?,
            log_enabled: logging
                .and_then(|table| table.get("enabled"))
                .map(|item| {
                    item.as_bool()
                        .ok_or(ConfigErrorKind::Field("logging.enabled"))
                })
                .transpose()?,
            warning_default: text(warnings, "default", "warnings.default")?,
            warning_levels,
            diagnostics_dir: text(diagnostics, "dir", "diagnostics.dir")?,
            module_path: directories(Some(root), MODULE_PATH, MODULE_PATH)?,
        })
    }
}

/// Whether `module_path` is a key of `item`, a table or an array of tables, or of
/// one inside it. The parser bounds the depth.
fn holds_module_path(item: &Item) -> bool {
    if let Some(table) = item.as_table_like() {
        return table.contains_key(MODULE_PATH)
            || table.iter().any(|(_, inner)| holds_module_path(inner));
    }
    if let Some(tables) = item.as_array_of_tables() {
        return tables.iter().any(|table| {
            table.contains_key(MODULE_PATH)
                || table.iter().any(|(_, inner)| holds_module_path(inner))
        });
    }
    item.as_array().is_some_and(|values| {
        values
            .iter()
            .any(|value| holds_module_path(&Item::Value(value.clone())))
    })
}

/// The nonempty string under `name`; `key` names it in an error.
fn text(
    table: Option<&dyn TableLike>,
    name: &str,
    key: &'static str,
) -> Result<Option<String>, ConfigErrorKind> {
    table
        .and_then(|table| table.get(name))
        .map(|item: &Item| {
            item.as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or(ConfigErrorKind::Field(key))
        })
        .transpose()
}

fn only(
    table: Option<&dyn TableLike>,
    names: &[&str],
    key: &'static str,
) -> Result<(), ConfigErrorKind> {
    match table {
        Some(table) if table.iter().any(|(name, _)| !names.contains(&name)) => {
            Err(ConfigErrorKind::Unknown(key))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
