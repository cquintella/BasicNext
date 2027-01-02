// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Civil date and time arithmetic of `DATE`, `TIME`, and `TIMESTAMP`, the
//! one implementation both backends use: `bn_interp::temporal` maps a failure
//! to its diagnostic, and the C ABI records it for the call site to report
//! (`bn_rt_failed`).

pub use bn_core_text::civil::{
    CivilDate, DAY_MS, MAX_YEAR, MIN_YEAR, civil_from_days, civil_time, days_from_civil,
    format_date, format_time, in_range, rfc3339, split, totimestamp,
};

use bn_core_text::temporal::{self, TemporalFailure};
use std::ffi::c_char;

use crate::trap_abi::{RuntimeFailure, value_or_failure};
use crate::{c_str, c_string};

/// [`rfc3339`] for a timestamp known to be in range (the wall clock).
#[must_use]
pub fn format_rfc3339(timestamp: i64) -> String {
    rfc3339(timestamp).unwrap_or_default()
}

/// The result of a temporal operation of the program, or the default once its
/// failure is recorded.
fn checked<T: Default>(outcome: Result<T, TemporalFailure>) -> T {
    value_or_failure(outcome.map_err(|failure| RuntimeFailure {
        code: failure.code,
        facts: vec![(failure.argument, failure.text)],
    }))
}

/// [`checked`] for a text: null once the failure is recorded.
fn checked_text(outcome: Result<String, TemporalFailure>) -> *mut c_char {
    checked(outcome.map(Some)).map_or(std::ptr::null_mut(), |text| c_string(&text))
}

/// `Date.Parse(str)`: returns days since 1970-01-01; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_date_parse(text: *const c_char) -> i32 {
    crate::ffi_boundary_abi::guarded_or_end(|| checked(temporal::date(c_str(text).unwrap_or(""))))
}

/// `Time.Parse(str)`: returns milliseconds since midnight; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_time_parse(text: *const c_char) -> i32 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        let millis = checked(temporal::time(c_str(text).unwrap_or("")));
        i32::try_from(millis).unwrap_or(0)
    })
}

/// `Timestamp.Parse(str)`: returns epoch milliseconds; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timestamp_parse(text: *const c_char) -> i64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        checked(temporal::timestamp(c_str(text).unwrap_or("")))
    })
}

/// `Timestamp.Format(ts)`: returns owned RFC 3339 string; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code allocating NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timestamp_format(timestamp: i64) -> *mut c_char {
    crate::ffi_boundary_abi::guarded_or_end(|| checked_text(temporal::format(timestamp)))
}

/// `TimeZone.Offset(tz, ts)`: returns offset in seconds; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timezone_offset(tz: *const c_char, timestamp: i64) -> i32 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        checked(temporal::zone_offset(c_str(tz).unwrap_or(""), timestamp))
    })
}

/// `TimeZone.IsDST(tz, ts)`: returns 1 if DST is active, 0 otherwise; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timezone_is_dst(tz: *const c_char, timestamp: i64) -> i32 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        i32::from(checked(temporal::zone_is_dst(
            c_str(tz).unwrap_or(""),
            timestamp,
        )))
    })
}

/// `Timestamp.AtZone(ts, tz)`: returns RFC 3339 text in zone; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code allocating NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timestamp_at_zone(
    timestamp: i64,
    tz: *const c_char,
) -> *mut c_char {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        let zone = c_str(tz).unwrap_or("");
        checked_text(temporal::at_zone(timestamp, zone))
    })
}

/// `Timestamp.FromLocal(date, time, tz)`: returns UTC timestamp; a failure is recorded for the site.
#[allow(unsafe_code)] // SAFETY: C ABI export for LLVM-emitted code reading NUL-terminated strings.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_temporal_timestamp_from_local(
    days: i32,
    millis: i32,
    tz: *const c_char,
) -> i64 {
    crate::ffi_boundary_abi::guarded_or_end(|| {
        let zone = c_str(tz).unwrap_or("");
        checked(temporal::from_local(days, millis, zone))
    })
}

#[cfg(test)]
#[path = "civil_tests.rs"]
mod tests;
