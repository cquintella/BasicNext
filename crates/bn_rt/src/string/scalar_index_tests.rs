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

#[test]
fn parallel_readers_keep_alternating_strings_independent() {
    let left = "a😀".repeat(MIN_BYTES);
    let right = "éか".repeat(MIN_BYTES);
    std::thread::scope(|scope| {
        for order in [0, 1] {
            let left = &left;
            let right = &right;
            scope.spawn(move || {
                for index in (order..MIN_BYTES * 2).step_by(2) {
                    assert_eq!(
                        read(left.as_bytes(), index),
                        ['a', '😀'].get(order).copied()
                    );
                    assert_eq!(
                        read(right.as_bytes(), index),
                        ['é', 'か'].get(order).copied()
                    );
                }
            });
        }
    });
    for value in [left, right] {
        forget(value.as_ptr().cast(), value.len() as u64);
    }
}
