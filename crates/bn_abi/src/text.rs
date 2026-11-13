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
