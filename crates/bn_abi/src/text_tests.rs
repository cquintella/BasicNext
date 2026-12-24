// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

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

#[test]
fn a_report_text_is_cut_between_characters_before_its_terminator() {
    let exact = "a".repeat(MAX_REPORT_TEXT_BYTES - 1);
    assert_eq!(crate::report_prefix(&exact), exact);
    let wide = "é".repeat(MAX_REPORT_TEXT_BYTES);
    assert_eq!(
        crate::report_prefix(&wide).len(),
        MAX_REPORT_TEXT_BYTES - 2,
        "a two-byte character does not fit in the last byte"
    );
}
