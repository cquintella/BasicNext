// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Policy and configuration parsing for compiler and runtime warning control.

use crate::{DiagId, Level};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct WarningPolicy {
    config_default: Option<Level>,
    config_levels: HashMap<DiagId, Level>,
    cli_levels: HashMap<DiagId, Level>,
    warnings_as_errors: bool,
}

impl WarningPolicy {
    /// The policy of the `[warnings]` settings: the default level and the
    /// level of each diagnostic code.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown diagnostic code, an invalid level or
    /// `allow` where it is not accepted.
    pub fn from_settings(
        default: Option<&str>,
        levels: &[(String, String)],
    ) -> Result<Self, String> {
        let mut policy = Self::default();
        if let Some(level) = default.map(parse_level).transpose()? {
            if level == Level::Allow {
                return Err("warning default cannot be allow".into());
            }
            policy.config_default = Some(level);
        }
        for (key, level) in levels {
            let id = DiagId::from_code(key)
                .ok_or_else(|| format!("unknown diagnostic code in warnings: {key}"))?;
            policy.set_config(id, parse_level(level)?)?;
        }
        Ok(policy)
    }

    /// # Errors
    ///
    /// Returns an error when `allow` is requested for a hard diagnostic.
    pub(crate) fn set_config(&mut self, id: DiagId, level: Level) -> Result<(), String> {
        validate_level(id, level)?;
        self.config_levels.insert(id, level);
        Ok(())
    }

    /// # Errors
    ///
    /// Returns an error when `allow` is requested for a hard diagnostic.
    pub fn set_cli(&mut self, id: DiagId, level: Level) -> Result<(), String> {
        validate_level(id, level)?;
        self.cli_levels.insert(id, level);
        Ok(())
    }

    pub fn set_warnings_as_errors(&mut self, enabled: bool) {
        self.warnings_as_errors = enabled;
    }

    #[must_use]
    pub fn level(&self, id: DiagId) -> Level {
        if !id.warnings_allowed() {
            return Level::Error;
        }
        if let Some(level) = self.cli_levels.get(&id) {
            return *level;
        }
        if self.warnings_as_errors {
            return Level::Error;
        }
        if let Some(level) = self.config_levels.get(&id) {
            return *level;
        }
        if let Some(level) = self.config_default {
            return level;
        }
        Level::Warn
    }
}

fn parse_level(value: &str) -> Result<Level, String> {
    match value {
        "allow" => Ok(Level::Allow),
        "warn" => Ok(Level::Warn),
        "error" => Ok(Level::Error),
        _ => Err(format!("invalid warning level: {value}")),
    }
}

fn validate_level(id: DiagId, level: Level) -> Result<(), String> {
    if level == Level::Allow && !id.warnings_allowed() {
        return Err(format!("cannot allow hard diagnostic {}", id.code()));
    }
    Ok(())
}
