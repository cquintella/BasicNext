// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Text and temporal core algorithms shared by the interpreter and native runtime.
//!
//! Holds:
//! - `parse_val`: string-to-float prefix parsing matching `VAL(...)` semantics.
//! - `is_timezone_id`: canonical IANA timezone identifier validation.
//! - Civil date/time conversions, RFC 3339 parsing and formatting.
//! - `output_tail`: held program output bounded to its last bytes.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

pub mod builtin;
pub mod civil;
pub mod console_buffer;
pub mod keyboard;
pub mod output_tail;
pub mod scalar_cursor;
pub mod temporal;
pub mod timezone;

/// Parses a numeric prefix from `text`, matching Basic Next `VAL` semantics.
/// Leading whitespace is trimmed. Trailing characters after the numeric prefix are ignored.
/// The prefix is an optional sign, digits, then an optional `.` and digits.
/// Returns `0.0` if no valid numeric prefix exists or if parsing fails.
#[must_use]
pub fn parse_val(text: &str) -> f64 {
    let text = text.trim_start();
    let bytes = text.as_bytes();
    let mut end = usize::from(bytes.first().is_some_and(|b| matches!(b, b'+' | b'-')));
    let digits = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if end == digits {
        return 0.0;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    text[..end].parse().unwrap_or(0.0)
}

/// A canonical IANA time-zone identifier as `TimeZone.Parse` accepts it.
/// `UTC`, or two or more `/`-separated parts, each starting with a letter
/// and continuing with letters, digits, `_`, `-`, `+`.
#[must_use]
pub fn is_timezone_id(text: &str) -> bool {
    bn_types::text::is_timezone_id(text)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
