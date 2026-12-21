// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;

#[test]
fn release_invalidates_the_cursor_before_address_reuse() {
    let mut bytes = "😀".repeat(MIN_BYTES).into_bytes();
    assert_eq!(read(&bytes, 1), Some('😀'));
    forget(bytes.as_ptr().cast(), bytes.len() as u64);
    bytes.fill(b'a');
    bytes[2] = b'b';
    assert_eq!(read(&bytes, 2), Some('b'));
}
