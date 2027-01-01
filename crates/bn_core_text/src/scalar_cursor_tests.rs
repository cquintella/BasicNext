// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::ScalarCursor;

#[test]
fn seeks_across_widths_nul_and_end_of_text() {
    let text = "a😀中é\0b";
    let mut cursor = ScalarCursor::default();
    for index in [0, 1, 2, 3, 4, 5, 6, 2, 2, 0, 5, usize::MAX, 1] {
        assert_eq!(cursor.read(text.as_bytes(), index), text.chars().nth(index));
    }
}

#[test]
fn a_cursor_survives_its_word() {
    for text in ["a😀中é\0b", "plain"] {
        let mut word = ScalarCursor::UNREAD;
        assert!(ScalarCursor::from_word(word, text.len()).is_none());
        for index in [3, 1, 4, 0, 2] {
            let mut cursor = ScalarCursor::from_word(word, text.len()).unwrap_or_default();
            assert_eq!(cursor.read(text.as_bytes(), index), text.chars().nth(index));
            word = cursor.to_word();
            assert_eq!(ScalarCursor::word_is_ascii(word), text.is_ascii());
        }
    }
    let past = ScalarCursor {
        scalar: 1 << 31,
        byte: 1 << 31,
        ascii: Some((1 << 32, false)),
    };
    assert_eq!(past.to_word(), ScalarCursor::UNREAD);
}

#[test]
fn a_read_before_the_position_walks_back_from_it() {
    let text = "a😀中é\0b".repeat(40);
    let characters: Vec<char> = text.chars().collect();
    let mut cursor = ScalarCursor::default();
    for index in (0..characters.len()).rev() {
        assert_eq!(cursor.read(text.as_bytes(), index), Some(characters[index]));
    }
    for step in [7, 31, 113] {
        for turn in 0..characters.len() {
            let index = turn * step % characters.len();
            assert_eq!(cursor.read(text.as_bytes(), index), Some(characters[index]));
        }
    }
}

#[test]
fn a_backward_scan_costs_as_much_as_a_forward_one() {
    let text = "a😀".repeat(4 * 1024);
    let count = text.chars().count();
    let time = |indexes: &mut dyn Iterator<Item = usize>| {
        let mut cursor = ScalarCursor::default();
        assert!(cursor.read(text.as_bytes(), count - 1).is_some());
        let start = std::time::Instant::now();
        for index in indexes {
            assert!(cursor.read(text.as_bytes(), index).is_some());
        }
        start.elapsed()
    };
    let forward = time(&mut (0..count));
    let backward = time(&mut (0..count).rev());
    // From the first byte each time, it costs hundreds of times more.
    assert!(
        backward < forward * 20,
        "forward {forward:?}, backward {backward:?}"
    );
}
