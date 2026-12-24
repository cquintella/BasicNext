// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_diag::Diagnostic;
use bn_source::Span;

use bn_core_text::civil::{self, DAY_MS};
use bn_core_text::temporal::{self, TemporalFailure};

#[must_use]
pub(crate) fn default_date() -> i32 {
    0
}

#[must_use]
pub(crate) fn default_time() -> u32 {
    0
}

/// # Errors
///
/// Returns the language diagnostic for a malformed value.
pub(crate) fn parse_date(text: &str, span: Span) -> Result<i32, Diagnostic> {
    temporal::date(text).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns the language diagnostic for a malformed value.
pub(crate) fn parse_time(text: &str, span: Span) -> Result<u32, Diagnostic> {
    temporal::time(text).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns the language diagnostic for a malformed value.
pub(crate) fn parse_timezone(text: &str, span: Span) -> Result<String, Diagnostic> {
    if bn_types::text::is_timezone_id(text) {
        Ok(text.to_string())
    } else {
        Err(temporal_error(
            bn_diag::DiagId::INVALID_TIMEZONE,
            format!("'{text}' is not a canonical IANA time-zone identifier"),
            span,
        ))
    }
}

/// # Errors
///
/// Returns the language diagnostic for a malformed value.
pub(crate) fn parse_rfc3339(text: &str, span: Span) -> Result<i64, Diagnostic> {
    temporal::timestamp(text).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns `FORMAT_OUT_OF_RANGE` outside 0001-01-01..9999-12-31.
pub fn format_rfc3339(timestamp: i64, span: Span) -> Result<String, Diagnostic> {
    temporal::format(timestamp).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns `INVALID_TIMEZONE` if the time zone is not supported.
pub(crate) fn timezone_offset(tz: &str, timestamp: i64, span: Span) -> Result<i32, Diagnostic> {
    temporal::zone_offset(tz, timestamp).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns `INVALID_TIMEZONE` if the time zone is not supported.
pub(crate) fn timezone_is_dst(tz: &str, timestamp: i64, span: Span) -> Result<bool, Diagnostic> {
    temporal::zone_is_dst(tz, timestamp).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns `INVALID_TIMEZONE` if unsupported, or `FORMAT_OUT_OF_RANGE` outside civil range.
pub(crate) fn format_at_zone(timestamp: i64, tz: &str, span: Span) -> Result<String, Diagnostic> {
    temporal::at_zone(timestamp, tz).map_err(|failure| diagnostic(failure, span))
}

/// # Errors
///
/// Returns `INVALID_TIMEZONE` if unsupported, or `FORMAT_OUT_OF_RANGE` outside civil range.
pub(crate) fn timestamp_from_local(
    days: i32,
    millis: i32,
    tz: &str,
    span: Span,
) -> Result<i64, Diagnostic> {
    temporal::from_local(days, millis, tz).map_err(|failure| diagnostic(failure, span))
}

#[must_use]
pub(crate) fn format_date(days: i32) -> String {
    civil::format_date(days)
}

#[must_use]
pub(crate) fn format_time(millis: u32) -> String {
    civil::format_time(millis)
}

/// # Errors
///
/// Returns `FORMAT_OUT_OF_RANGE` outside the representable range.
pub fn date_from_timestamp(timestamp: i64, span: Span) -> Result<i32, Diagnostic> {
    Ok(split_timestamp(timestamp, span)?.0)
}

/// # Errors
///
/// Returns `FORMAT_OUT_OF_RANGE` outside the representable range.
pub fn time_from_timestamp(timestamp: i64, span: Span) -> Result<u32, Diagnostic> {
    Ok(split_timestamp(timestamp, span)?.1)
}

/// # Errors
///
/// Returns `FORMAT_OUT_OF_RANGE` outside the representable range.
pub fn timestamp_from_date_time(days: i32, millis: u32, span: Span) -> Result<i64, Diagnostic> {
    require_civil_date(days, span)?;
    if millis > 86_399_999 {
        return Err(temporal_error(
            bn_diag::DiagId::INVALID_TIME,
            "TIME must be in 00:00:00.000..23:59:59.999",
            span,
        ));
    }
    (i128::from(days) * DAY_MS)
        .checked_add(i128::from(millis))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| {
            temporal_error(
                bn_diag::DiagId::FORMAT_OUT_OF_RANGE,
                "TIMESTAMP is outside 0001-01-01..9999-12-31",
                span,
            )
        })
}

fn split_timestamp(timestamp: i64, span: Span) -> Result<(i32, u32), Diagnostic> {
    civil::split(timestamp).ok_or_else(|| out_of_range(span))
}

fn require_civil_date(days: i32, span: Span) -> Result<(), Diagnostic> {
    if civil::in_range(days) {
        Ok(())
    } else {
        Err(out_of_range(span))
    }
}

fn out_of_range(span: Span) -> Diagnostic {
    diagnostic(TemporalFailure::out_of_range(), span)
}

/// The diagnostic of `failure`, whose code the registry has.
fn diagnostic(failure: TemporalFailure, span: Span) -> Diagnostic {
    let id = bn_diag::DiagId::from_code(failure.code).unwrap_or(bn_diag::DiagId::INVALID_IR);
    temporal_error(id, failure.text, span)
}

fn temporal_error(id: bn_diag::DiagId, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::single_text(id, message, span)
}
