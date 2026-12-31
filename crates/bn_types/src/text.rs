// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Canonical text of scalar values: what `PRINT` writes and what `AS STRING`
//! yields (console.md, "Stream macros"). The interpreter and the native
//! runtime both call these, so the two backends cannot drift.

use crate::FloatType;

/// `INTEGER` family: plain decimal with a leading `-` when negative.
#[must_use]
pub fn integer(value: i128) -> String {
    value.to_string()
}

/// `FLOAT` family: the shortest decimal that round-trips to `ty`, always
/// with a decimal point or exponent, and `NAN`, `INF`, `-INF` for special
/// values. A `FLOAT32` value is carried widened in `value`; narrowing it back
/// is exact.
#[must_use]
pub fn float(value: f64, ty: FloatType) -> String {
    if value.is_nan() {
        return "NAN".into();
    }
    if value == f64::INFINITY {
        return "INF".into();
    }
    if value == f64::NEG_INFINITY {
        return "-INF".into();
    }
    #[allow(clippy::cast_possible_truncation, reason = "exact: value holds an f32")]
    let mut text = match ty {
        FloatType::Float32 => (value as f32).to_string(),
        FloatType::Float64 => value.to_string(),
    };
    if !text.contains(['.', 'e', 'E']) {
        text.push_str(".0");
    }
    text
}

/// `PRINT` of an `Error` (language/0.7/error.md):
/// `Error <Code> in <Operation>: <Message> (cause: <Cause>)`. An empty
/// `Operation` or `Cause`, from a producer not yet migrated, is left out.
#[must_use]
pub fn error(code: i64, operation: &str, message: &str, cause: &str) -> String {
    let mut text = format!("Error {code}");
    if !operation.is_empty() {
        text.push_str(" in ");
        text.push_str(operation);
    }
    text.push_str(": ");
    text.push_str(message);
    if !cause.is_empty() {
        text.push_str(" (cause: ");
        text.push_str(cause);
        text.push(')');
    }
    text
}

/// `BOOLEAN`: `TRUE` or `FALSE`.
#[must_use]
pub const fn boolean(value: bool) -> &'static str {
    if value { "TRUE" } else { "FALSE" }
}

/// A canonical IANA time-zone identifier as `TimeZone.Parse` accepts it
/// (`temporal.md`): `UTC`, or two or more `/`-separated parts, each starting
/// with a letter and continuing with letters, digits, `_`, `-`, `+`.
#[must_use]
pub fn is_timezone_id(text: &str) -> bool {
    text == "UTC"
        || text.split('/').count() >= 2
            && text.split('/').all(|part| {
                let mut characters = part.chars();
                characters
                    .next()
                    .is_some_and(|first| first.is_ascii_alphabetic())
                    && characters.all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '+')
                    })
            })
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;

/// Encodes text for a delimiter- and NUL-free native constant.
#[must_use]
pub fn hex(text: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(text.len().saturating_mul(2));
    for byte in text.bytes() {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    encoded
}

/// Decodes a native diagnostic constant to UTF-8 text.
#[must_use]
pub fn unhex(hex: &str) -> Option<String> {
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(hex.get(index..index + 2)?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

/// Classes whose objects never show what they are.
const SECRET_CLASSES: [&str; 3] = ["Secret", "SecretKey", "PrivateKey"];

/// What stands for an object of a secret class.
const SECRET_TEXT: &str = "***";

/// What `PRINT` writes for an object of `class`: the name without its module,
/// or `***` for a secret class.
#[must_use]
pub fn class_name(class: &str) -> &str {
    let short = class.rsplit('.').next().unwrap_or(class);
    if SECRET_CLASSES.contains(&short) {
        SECRET_TEXT
    } else {
        short
    }
}

/// A type name as the program writes it: without the `#<n>.` that the
/// toolchain puts before the name of an imported type.
#[must_use]
pub fn declared_name(name: &str) -> &str {
    name.strip_prefix('#')
        .and_then(|rest| rest.split_once('.'))
        .map_or(name, |(_, declared)| declared)
}
