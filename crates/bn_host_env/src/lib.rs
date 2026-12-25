// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Env` — the one environment-reading implementation both backends call.
//! This crate holds the execution policy, portable failure codes,
//! and [`get`] / [`has`]. It contains no `unsafe` code and reads the process
//! environment via `std::env::var_os`.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::{env, ffi::OsString};

pub use bn_types::error_codes::env::*;

/// The execution policy in force for environment access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub allowed: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self { allowed: true }
    }
}

/// Why an environment operation produced `Error`: matches the fields of
/// the Basic Next Error contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: i32,
    pub operation: &'static str,
    pub message: String,
    pub cause: String,
}

impl Failure {
    pub fn new(
        code: i32,
        operation: &'static str,
        message: impl Into<String>,
        cause: impl Into<String>,
    ) -> Self {
        Self {
            code,
            operation,
            message: message.into(),
            cause: cause.into(),
        }
    }
}

fn check_name(name: &str, operation: &'static str) -> Result<(), Failure> {
    if name.is_empty() || name.contains('=') || name.contains('\0') {
        let quoted = format!("{name:?}");
        return Err(Failure::new(
            INVALID_NAME,
            operation,
            bn_catalog::fill("env", "invalid_name.message", &[("name", &quoted)]),
            bn_catalog::text("env", "invalid_name.cause"),
        ));
    }
    Ok(())
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn check_policy(policy: &Policy, operation: &'static str) -> Result<(), Failure> {
    if !policy.allowed {
        return Err(Failure::new(
            POLICY_DENIED,
            operation,
            bn_catalog::text("env", "policy_denied.message"),
            bn_catalog::text("env", "policy_denied.cause"),
        ));
    }
    Ok(())
}

/// Reads the value of an environment variable.
///
/// Checked in order:
/// 1. Name is non-empty, contains no `=` and no NUL (`INVALID_NAME`).
/// 2. Policy allows the read (`POLICY_DENIED`).
/// 3. Variable is present (`NOT_SET`).
/// 4. Value is valid UTF-8 (`INVALID_UTF8`).
///
/// # Errors
///
/// Returns a [`Failure`] if the name is invalid, policy is denied, variable
/// is not set, or the value is not valid UTF-8.
pub fn get(name: &str, policy: &Policy) -> Result<String, Failure> {
    let op = bn_catalog::text("env", "op.get");
    check_name(name, op)?;
    check_policy(policy, op)?;
    value_of(name, env::var_os(name))
}

/// Turns what the environment holds for `name` into the `Get` result:
/// absent → `NOT_SET`, not UTF-8 → `INVALID_UTF8`. Separate from the read so
/// both outcomes are testable without changing the process environment.
fn value_of(name: &str, value: Option<OsString>) -> Result<String, Failure> {
    let op = bn_catalog::text("env", "op.get");
    let val = value.ok_or_else(|| {
        Failure::new(
            NOT_SET,
            op,
            bn_catalog::fill("env", "variable.unset.message", &[("name", &name)]),
            bn_catalog::text("env", "variable.unset.cause"),
        )
    })?;

    val.into_string().map_err(|_| {
        Failure::new(
            INVALID_UTF8,
            op,
            bn_catalog::fill("env", "variable.not_utf8.message", &[("name", &name)]),
            bn_catalog::text("env", "variable.not_utf8.cause"),
        )
    })
}

/// Checks whether an environment variable is present in the environment.
///
/// Returns `Ok(true)` if set, `Ok(false)` if absent.
/// Errors if name is invalid or policy denies the read.
///
/// # Errors
///
/// Returns a [`Failure`] if the name is invalid or policy is denied.
pub fn has(name: &str, policy: &Policy) -> Result<bool, Failure> {
    let op = bn_catalog::text("env", "op.has");
    check_name(name, op)?;
    check_policy(policy, op)?;

    Ok(env::var_os(name).is_some())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
