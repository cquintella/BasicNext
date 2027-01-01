// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;
use crate::string::{
    bn_rt_str_concat_owned, bn_rt_str_index_utf8, bn_rt_str_release, c_string, slice_from_raw,
};
use std::sync::atomic::AtomicPtr;
use std::time::{Duration, Instant};

/// A `STRING` of the test, released at its end.
struct Text(*mut c_char);

impl Text {
    fn new(text: &str) -> Self {
        Self(c_string(text))
    }

    fn at(&self, index: usize) -> Option<char> {
        read(self.0, slice_from_raw(self.0)?, index)
    }

    fn append(&mut self, added: &str) {
        let added = Self::new(added);
        let joined = bn_rt_str_concat_owned(self.0, -1, added.0, -1);
        bn_rt_str_release(self.0);
        self.0 = joined;
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        bn_rt_str_release(self.0);
    }
}

#[test]
fn release_invalidates_the_cursor_before_address_reuse() {
    for round in 0..64 {
        let wide = Text::new(&"😀".repeat(MIN_BYTES));
        assert_eq!(wide.at(MIN_BYTES - 1), Some('😀'), "round {round}");
        drop(wide);
        // The same size: the allocator gives the block back.
        let narrow = Text::new(&format!("aab{}", "a".repeat(4 * MIN_BYTES - 3)));
        assert_eq!(narrow.at(2), Some('b'), "round {round}");
    }
}

#[test]
fn parallel_readers_keep_alternating_strings_independent() {
    let (left, right) = (
        Text::new(&"a😀".repeat(MIN_BYTES)),
        Text::new(&"éか".repeat(MIN_BYTES)),
    );
    let (left_ptr, right_ptr) = (AtomicPtr::new(left.0), AtomicPtr::new(right.0));
    let at = |text: &AtomicPtr<c_char>, index| {
        let text = text.load(Ordering::Relaxed);
        read(text, slice_from_raw(text)?, index)
    };
    std::thread::scope(|scope| {
        for order in [0, 1] {
            let (at, left, right) = (&at, &left_ptr, &right_ptr);
            scope.spawn(move || {
                for index in (order..MIN_BYTES * 2).step_by(2) {
                    assert_eq!(at(left, index), ['a', '😀'].get(order).copied());
                    assert_eq!(at(right, index), ['é', 'か'].get(order).copied());
                }
            });
        }
    });
}

#[test]
fn a_text_that_grows_in_place_reads_what_was_added() {
    let mut text = Text::new(&"a".repeat(MIN_BYTES));
    text.append("b");
    let block = text.0;
    assert_eq!(text.at(MIN_BYTES), Some('b'));
    text.append("c");
    assert_eq!(text.at(MIN_BYTES + 1), Some('c'));
    text.append("é");
    assert_eq!(text.at(MIN_BYTES + 2), Some('é'));
    text.append("d😀");
    assert_eq!(text.at(MIN_BYTES + 4), Some('😀'));
    assert_eq!(text.at(MIN_BYTES + 5), None);
    assert_eq!(text.at(0), Some('a'));
    assert_eq!(text.0, block, "the appends stayed in one block");
}

#[test]
fn a_static_literal_is_read_without_a_prefix() {
    #[repr(C, align(8))]
    struct Literal {
        header: crate::string::StringHeader,
        payload: [u8; 2 * MIN_BYTES],
    }
    let mut payload = [b'a'; 2 * MIN_BYTES];
    payload[MIN_BYTES..MIN_BYTES + 2].copy_from_slice("é".as_bytes());
    let literal = Literal {
        header: crate::string::StringHeader {
            ref_count: crate::string::IMMORTAL_REF_COUNT.into(),
            len: payload.len() as u64,
        },
        payload,
    };
    let text = std::ptr::from_ref(&literal)
        .cast::<c_char>()
        .wrapping_add(crate::string::HEADER_SIZE);
    for (index, expected) in [(MIN_BYTES, 'é'), (MIN_BYTES + 1, 'a'), (0, 'a')] {
        assert_eq!(read(text, &literal.payload, index), Some(expected));
    }
}

/// Reads `count` texts in turn, character by character, and gives the time of
/// one read.
fn time_of_one_read(count: usize) -> Duration {
    const READS: u32 = 400;
    let texts: Vec<_> = (0..count)
        .map(|_| c_string(&"a😀".repeat(16 * 1024)))
        .collect();
    let start = Instant::now();
    for index in 0..READS.cast_signed() {
        let expected = crate::string::pack_utf8(if index % 2 == 0 { 'a' } else { '😀' });
        for text in &texts {
            let read = bn_rt_str_index_utf8(*text, index, std::ptr::null());
            assert_eq!(read, expected);
        }
    }
    let spent = start.elapsed();
    for text in texts {
        bn_rt_str_release(text);
    }
    spent / READS / u32::try_from(count).expect("a small count")
}

#[test]
fn texts_read_in_turn_keep_their_positions_however_many_they_are() {
    let few = time_of_one_read(2);
    let many = time_of_one_read(16);
    // A lost position costs a pass over the 80 KB of the text at each read,
    // hundreds of times the cost of one step.
    assert!(many < few * 20, "2 texts: {few:?}; 16 texts: {many:?}");
}
