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
///
/// # Safety
///
/// If `text` is non-null, it must be valid to read bytes from `text` up to the
/// first NUL terminator or `MAX_REPORT_TEXT_BYTES + 1` bytes, whichever comes
/// first.
///
/// # Errors
///
/// Returns [`BN_TEXT_UNTERMINATED`] if no NUL byte is found within
/// [`MAX_REPORT_TEXT_BYTES`] bytes.
#[allow(
    unsafe_code,
    reason = "copies a caller-supplied C string up to the report bound"
)]
pub unsafe fn copy_terminated(text: *const c_char) -> Result<CString, i32> {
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
///
/// # Safety
///
/// If `text` is non-null, it must be valid to read bytes from `text` up to the
/// first NUL terminator or `MAX_REPORT_TEXT_BYTES + 1` bytes, whichever comes
/// first.
#[must_use]
#[allow(
    unsafe_code,
    reason = "reads a caller-supplied C string up to the report bound"
)]
pub unsafe fn bounded_text(text: *const c_char) -> Option<String> {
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

/// A non-empty NUL-terminated host string. Null, empty, unterminated within
/// [`MAX_REPORT_TEXT_BYTES`], or non-UTF-8 text returns `None`.
///
/// # Safety
///
/// If `text` is non-null, it must be valid to read bytes from `text` up to the
/// first NUL terminator or `MAX_REPORT_TEXT_BYTES + 1` bytes, whichever comes
/// first.
#[must_use]
#[allow(
    unsafe_code,
    reason = "reads a caller-supplied C string up to the report bound"
)]
pub unsafe fn bounded_non_empty_text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: caller upholds the `bounded_text` safety contract for `text`.
    let value = unsafe { bounded_text(text) }?;
    (!value.is_empty()).then_some(value)
}

/// Borrows a non-empty `'static` NUL-terminated C string without heap
/// allocation, scanning at most [`MAX_REPORT_TEXT_BYTES`] bytes for NUL.
/// Returns `None` if `text` is null, empty, unterminated within
/// [`MAX_REPORT_TEXT_BYTES`], or not valid UTF-8.
///
/// # Safety
///
/// If `text` is non-null, it must point to immutable `'static` memory valid for
/// reads up to the first NUL terminator or `MAX_REPORT_TEXT_BYTES + 1` bytes,
/// whichever comes first.
#[must_use]
#[allow(
    unsafe_code,
    reason = "borrows a static caller-supplied C string up to the report bound"
)]
pub unsafe fn bounded_static_str(text: *const c_char) -> Option<&'static str> {
    if text.is_null() {
        return None;
    }
    let bytes = text.cast::<u8>();
    for index in 0..=MAX_REPORT_TEXT_BYTES {
        if read_byte(bytes, index) == 0 {
            if index == 0 {
                return None;
            }
            // SAFETY: caller guarantees `text` points to immutable `'static`
            // memory valid for `index` bytes before the NUL terminator.
            let slice = unsafe { std::slice::from_raw_parts(bytes, index) };
            return std::str::from_utf8(slice).ok();
        }
    }
    None
}

/// The most bytes one console or file write accepts.
pub const HOST_TRANSFER_MAX_BYTES: usize = 1024 * 1024;

/// The most bytes one host-owned `STRING` allocation accepts across `bn_host_v1`.
pub const HOST_STRING_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The `count` bytes at `bytes`. A zero count is empty and does not read.
///
/// # Safety
///
/// When `count` is non-zero, `bytes` must be non-null and valid for reads of
/// `count` bytes for lifetime `'a`.
#[must_use]
#[allow(unsafe_code, reason = "reads the byte span the caller already bounded")]
pub unsafe fn bounded_bytes<'a>(bytes: *const u8, count: usize) -> &'a [u8] {
    if count == 0 {
        return &[];
    }
    // SAFETY: `count` is non-zero. The caller guarantees `bytes` is valid for
    // `count` bytes for `'a`.
    unsafe { std::slice::from_raw_parts(bytes, count) }
}

/// Validates `length` against [`HOST_TRANSFER_MAX_BYTES`] and `bytes` for null,
/// returning the bounded transfer slice.
///
/// # Safety
///
/// When `length > 0` and `bytes` is non-null, `bytes` must be valid for reads of
/// `length` bytes for lifetime `'a`.
#[must_use]
#[allow(unsafe_code, reason = "reads a bounded transfer slice")]
pub unsafe fn transfer_slice<'a>(bytes: *const u8, length: i64) -> Option<&'a [u8]> {
    let count = usize::try_from(length).ok()?;
    if count > HOST_TRANSFER_MAX_BYTES || (bytes.is_null() && count > 0) {
        return None;
    }
    // SAFETY: `bytes` is non-null when `count > 0` and caller guarantees `count` readable bytes.
    Some(unsafe { bounded_bytes(bytes, count) })
}

/// Validates `length` against [`HOST_TRANSFER_MAX_BYTES`] and `bytes` for null,
/// returning the bounded mutable transfer slice.
///
/// # Safety
///
/// When `length > 0` and `bytes` is non-null, `bytes` must be valid for writes
/// of `length` bytes for lifetime `'a`.
#[must_use]
#[allow(unsafe_code, reason = "writes a bounded mutable transfer slice")]
pub unsafe fn transfer_slice_mut<'a>(bytes: *mut u8, length: i64) -> Option<&'a mut [u8]> {
    let count = usize::try_from(length).ok()?;
    if count > HOST_TRANSFER_MAX_BYTES || (bytes.is_null() && count > 0) {
        return None;
    }
    if count == 0 {
        return Some(&mut []);
    }
    // SAFETY: `bytes` is non-null when `count > 0` and caller guarantees `count` writable bytes.
    Some(unsafe { std::slice::from_raw_parts_mut(bytes, count) })
}

/// Validates `length` against [`HOST_STRING_MAX_BYTES`] and `bytes` for null,
/// returning the bounded UTF-8 candidate byte slice for [`crate::BnStringNew`].
///
/// # Safety
///
/// When `length > 0` and `bytes` is non-null, `bytes` must be valid for reads of
/// `length` bytes for lifetime `'a`.
#[must_use]
#[allow(unsafe_code, reason = "reads a bounded string allocation slice")]
pub unsafe fn string_slice<'a>(bytes: *const u8, length: i64) -> Option<&'a [u8]> {
    let count = usize::try_from(length).ok()?;
    if count > HOST_STRING_MAX_BYTES || (bytes.is_null() && count > 0) {
        return None;
    }
    // SAFETY: `bytes` is non-null when `count > 0` and caller guarantees `count` readable bytes.
    Some(unsafe { bounded_bytes(bytes, count) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(unsafe_code, reason = "exercises bounded_static_str C ABI helper")]
    fn bounded_static_str_borrows_valid_and_rejects_invalid() {
        static INVALID_UTF8: [u8; 3] = [0xFF, 0xFE, 0];
        static OVERLONG: [u8; MAX_REPORT_TEXT_BYTES + 2] = [b'a'; MAX_REPORT_TEXT_BYTES + 2];

        // SAFETY: null pointer satisfies bounded_static_str contract.
        assert_eq!(unsafe { bounded_static_str(std::ptr::null()) }, None);
        // SAFETY: empty static C string satisfies bounded_static_str contract.
        assert_eq!(unsafe { bounded_static_str(c"".as_ptr()) }, None);
        // SAFETY: valid static C string satisfies bounded_static_str contract.
        let node = unsafe { bounded_static_str(c"Node".as_ptr()) };
        assert_eq!(node, Some("Node"));
        // SAFETY: NUL-terminated static buffer satisfies bounded_static_str contract.
        let invalid = unsafe { bounded_static_str(INVALID_UTF8.as_ptr().cast()) };
        assert_eq!(invalid, None);
        // SAFETY: static buffer exceeds MAX_REPORT_TEXT_BYTES + 1 readable bytes.
        let overlong = unsafe { bounded_static_str(OVERLONG.as_ptr().cast()) };
        assert_eq!(overlong, None);
    }
}
