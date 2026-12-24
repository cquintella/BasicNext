// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Parsing functions for Basic Next temporal literals and types:
//! DATE (`YYYY-MM-DD`), TIME (`HH:MM:SS.mmm`), and RFC 3339 TIMESTAMP.

use super::civil::{self, DAY_MS, days_from_civil};
use super::timezone;

/// Why a temporal operation of the program failed: the diagnostic both
/// backends report.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporalFailure {
    /// The registry code.
    pub code: &'static str,
    /// The name of the one argument the code takes.
    pub argument: &'static str,
    /// The value of that argument.
    pub text: String,
}

impl TemporalFailure {
    fn new(code: &str, argument: &'static str, text: String) -> Self {
        Self {
            code: bn_catalog::text("temporal", code),
            argument,
            text,
        }
    }

    /// A date or timestamp outside the civil range.
    #[must_use]
    pub fn out_of_range() -> Self {
        Self::new(
            "msg.format_out_of_range",
            "message",
            civil::RANGE_ERROR.to_owned(),
        )
    }

    /// The failure of an operation on `zone`: the zone, or a time in it.
    fn of_zone(zone: &str) -> Self {
        if timezone::is_known_timezone(zone) {
            return Self::out_of_range();
        }
        let refused = bn_catalog::text("temporal", "msg.timezone_not_supported");
        Self::new(
            "msg.invalid_timezone",
            "detail",
            format!("'{zone}' {refused}"),
        )
    }
}

/// `Date.Parse`: days since 1970-01-01.
///
/// # Errors
///
/// `INVALID_DATE` for another form or a day the calendar does not have.
pub fn date(text: &str) -> Result<i32, TemporalFailure> {
    let invalid = |text| TemporalFailure::new("msg.invalid_date", "detail", text);
    let (year, month, day) = parse_ymd(text)
        .ok_or_else(|| invalid(bn_catalog::text("temporal", "msg.date_form").to_owned()))?;
    days_from_civil(year, month, day).ok_or_else(|| {
        invalid(bn_catalog::fill(
            "temporal",
            "msg.date_not_valid",
            &[("text", &text)],
        ))
    })
}

/// `Time.Parse`: milliseconds since midnight.
///
/// # Errors
///
/// `INVALID_TIME` for another form.
pub fn time(text: &str) -> Result<u32, TemporalFailure> {
    parse_hms(text, true).ok_or_else(|| {
        let form = bn_catalog::text("temporal", "msg.time_form").to_owned();
        TemporalFailure::new("msg.invalid_time", "detail", form)
    })
}

/// `Timestamp.Parse`: epoch milliseconds.
///
/// # Errors
///
/// `PARSE_ERROR` for another form or a time outside the civil range.
pub fn timestamp(text: &str) -> Result<i64, TemporalFailure> {
    parse_rfc3339(text).ok_or_else(|| {
        TemporalFailure::new(
            "msg.parse_error",
            "message",
            bn_catalog::fill("temporal", "msg.timestamp_not_valid", &[("text", &text)]),
        )
    })
}

/// `Timestamp.Format`.
///
/// # Errors
///
/// `FORMAT_OUT_OF_RANGE` outside 0001-01-01..9999-12-31.
pub fn format(timestamp: i64) -> Result<String, TemporalFailure> {
    civil::rfc3339(timestamp).ok_or_else(TemporalFailure::out_of_range)
}

/// `TimeZone.Offset`: seconds from UTC at `timestamp`.
///
/// # Errors
///
/// `INVALID_TIMEZONE` for a zone the runtime does not have.
pub fn zone_offset(zone: &str, timestamp: i64) -> Result<i32, TemporalFailure> {
    timezone::timezone_offset(zone, timestamp).ok_or_else(|| TemporalFailure::of_zone(zone))
}

/// `TimeZone.IsDST`.
///
/// # Errors
///
/// `INVALID_TIMEZONE` for a zone the runtime does not have.
pub fn zone_is_dst(zone: &str, timestamp: i64) -> Result<bool, TemporalFailure> {
    timezone::timezone_is_dst(zone, timestamp).ok_or_else(|| TemporalFailure::of_zone(zone))
}

/// `Timestamp.AtZone`.
///
/// # Errors
///
/// `INVALID_TIMEZONE`, or `FORMAT_OUT_OF_RANGE` outside the civil range.
pub fn at_zone(timestamp: i64, zone: &str) -> Result<String, TemporalFailure> {
    timezone::format_at_zone(timestamp, zone).ok_or_else(|| TemporalFailure::of_zone(zone))
}

/// `Timestamp.FromLocal`.
///
/// # Errors
///
/// `INVALID_TIMEZONE`, or `FORMAT_OUT_OF_RANGE` outside the civil range.
pub fn from_local(days: i32, millis: i32, zone: &str) -> Result<i64, TemporalFailure> {
    timezone::timestamp_from_local(days, millis, zone).ok_or_else(|| TemporalFailure::of_zone(zone))
}

/// Parses a date string `YYYY-MM-DD` into `(year, month, day)`.
#[must_use]
pub fn parse_ymd(text: &str) -> Option<(i32, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_digits(&text[0..4])?;
    let month = u32::try_from(parse_digits(&text[5..7])?).ok()?;
    let day = u32::try_from(parse_digits(&text[8..10])?).ok()?;
    Some((i32::try_from(year).ok()?, month, day))
}

/// Parses a date string `YYYY-MM-DD` returning days since 1970-01-01.
#[must_use]
pub fn parse_date(text: &str) -> Option<i32> {
    let (year, month, day) = parse_ymd(text)?;
    days_from_civil(year, month, day)
}

/// Parses a time string `HH:MM:SS` or `HH:MM:SS.mmm` into milliseconds since midnight.
/// If `require_millis` is true, `.mmm` must be present.
#[must_use]
pub fn parse_hms(text: &str, require_millis: bool) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() < 8 || bytes[2] != b':' || bytes[5] != b':' {
        return None;
    }
    let hour = u32::try_from(parse_digits(&text[0..2])?).ok()?;
    let minute = u32::try_from(parse_digits(&text[3..5])?).ok()?;
    let second = u32::try_from(parse_digits(text.get(6..8)?)?).ok()?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis = if bytes.len() == 8 && !require_millis {
        0
    } else if bytes.get(8) == Some(&b'.') {
        let fraction = bytes.get(9..)?;
        if fraction.is_empty()
            || fraction.iter().any(|byte| !byte.is_ascii_digit())
            || (require_millis && fraction.len() != 3)
            || fraction
                .get(3..)
                .is_some_and(|rest| rest.iter().any(|byte| *byte != b'0'))
        {
            return None;
        }
        fraction
            .iter()
            .take(3)
            .chain(std::iter::repeat_n(
                &b'0',
                3_usize.saturating_sub(fraction.len()),
            ))
            .try_fold(0_u32, |value, byte| {
                value.checked_mul(10)?.checked_add(u32::from(*byte - b'0'))
            })?
    } else {
        return None;
    };
    Some(hour * 3_600_000 + minute * 60_000 + second * 1_000 + millis)
}

/// Parses an RFC 3339 timestamp string into epoch milliseconds.
#[must_use]
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    let separator = text.find('T')?;
    let (date, rest) = text.split_at(separator);
    let rest = rest.get(1..)?;
    let (time, offset) = split_offset(rest)?;
    let days = {
        let (year, month, day) = parse_ymd(date)?;
        days_from_civil(year, month, day)?
    };
    let millis = parse_hms(time, false)?;
    let utc = i128::from(days) * DAY_MS + i128::from(millis) - i128::from(offset);
    let timestamp = i64::try_from(utc).ok()?;
    let utc_days = i32::try_from(i128::from(timestamp).div_euclid(DAY_MS)).ok()?;
    if civil::in_range(utc_days) {
        Some(timestamp)
    } else {
        None
    }
}

fn split_offset(text: &str) -> Option<(&str, i32)> {
    if let Some(time) = text.strip_suffix('Z') {
        return Some((time, 0));
    }
    let sign_index = text.rfind(['+', '-'])?;
    if sign_index < 8 {
        return None;
    }
    let (time, offset) = text.split_at(sign_index);
    let sign = if offset.starts_with('+') { 1 } else { -1 };
    let offset = &offset[1..];
    if offset.len() != 5 || offset.as_bytes()[2] != b':' {
        return None;
    }
    let hours = i32::try_from(parse_digits(&offset[0..2])?).ok()?;
    let minutes = i32::try_from(parse_digits(&offset[3..5])?).ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some((time, sign * (hours * 3_600_000 + minutes * 60_000)))
}

fn parse_digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
#[path = "temporal_tests.rs"]
mod tests;
