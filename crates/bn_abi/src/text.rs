// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Bounded copy of a NUL-terminated report string.

use std::ffi::{CString, c_char};

use crate::{BN_TEXT_UNTERMINATED, MAX_REPORT_TEXT_BYTES};

/// Copies `text`. A null pointer is an empty string. No terminator inside
/// [`MAX_REPORT_TEXT_BYTES`] is [`BN_TEXT_UNTERMINATED`], and nothing past
/// that bound is read.
pub(crate) fn copy_terminated(text: *const c_char) -> Result<CString, i32> {
    if text.is_null() {
        return Ok(CString::default());
    }
    let bytes = text.cast::<u8>();
    let mut owned = Vec::new();
    for index in 0..MAX_REPORT_TEXT_BYTES {
        let byte = read_byte(bytes, index);
        if byte == 0 {
            return c_string(owned);
        }
        owned.push(byte);
    }
    if read_byte(bytes, MAX_REPORT_TEXT_BYTES) == 0 {
        return c_string(owned);
    }
    Err(BN_TEXT_UNTERMINATED)
}

/// One byte at `index`. `index` is at most [`MAX_REPORT_TEXT_BYTES`].
#[allow(unsafe_code, reason = "a C string has no safe bounded read")]
fn read_byte(bytes: *const u8, index: usize) -> u8 {
    // SAFETY: the caller passes a non-null string and an index inside the bound.
    let at = unsafe { bytes.add(index) };
    // SAFETY: one byte at that index. The scan does not read any further.
    unsafe { at.read() }
}

/// `bytes` contains no NUL: the scan stopped at the first one.
fn c_string(bytes: Vec<u8>) -> Result<CString, i32> {
    CString::new(bytes).map_err(|_error| BN_TEXT_UNTERMINATED)
}

/// A NUL-terminated host string. A null pointer is empty. No terminator
/// inside [`MAX_REPORT_TEXT_BYTES`], or text that is not UTF-8, is `None`.
#[must_use]
pub fn bounded_text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return Some(String::new());
    }
    let bytes = text.cast::<u8>();
    let mut owned = Vec::new();
    for index in 0..=MAX_REPORT_TEXT_BYTES {
        let byte = read_byte(bytes, index);
        if byte == 0 {
            return String::from_utf8(owned).ok();
        }
        if index == MAX_REPORT_TEXT_BYTES {
            return None;
        }
        owned.push(byte);
    }
    None
}

/// The `count` bytes at `bytes`. A zero count is empty and does not read.
#[must_use]
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "reads the byte span the caller already bounded"
)]
pub fn bounded_bytes<'a>(bytes: *const u8, count: usize) -> &'a [u8] {
    if count == 0 {
        return &[];
    }
    // SAFETY: `count` is non-zero. The caller rejected a null pointer and
    // capped `count` before this read.
    unsafe { std::slice::from_raw_parts(bytes, count) }
}
