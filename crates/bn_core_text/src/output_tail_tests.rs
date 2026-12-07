// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Held output keeps its order and at most its last `OUTPUT_TAIL_BYTES` bytes.

use super::{OUTPUT_TAIL_BYTES, OutputTail, TakenOutput};

#[test]
fn parts_keep_their_order_and_join_runs_of_one_stream() {
    let mut tail = OutputTail::new();
    tail.push(false, b"a");
    tail.push(false, b"b\n");
    tail.push(true, b"e\n");
    tail.push(false, b"c\n");
    assert_eq!(
        tail.take(),
        TakenOutput {
            dropped: 0,
            parts: vec![
                (false, b"ab\n".to_vec()),
                (true, b"e\n".to_vec()),
                (false, b"c\n".to_vec()),
            ],
        }
    );
    assert!(tail.is_empty());
}

#[test]
fn the_bound_drops_the_oldest_whole_lines() {
    let mut tail = OutputTail::new();
    let mut line = vec![b'y'; 1023];
    line.push(b'\n');
    for _ in 0..OUTPUT_TAIL_BYTES / 1024 + 2 {
        tail.push(false, &line);
    }
    let taken = tail.take();
    let kept: usize = taken.parts.iter().map(|(_, bytes)| bytes.len()).sum();
    assert_eq!(kept, OUTPUT_TAIL_BYTES);
    assert_eq!(taken.dropped, 2 * 1024);
}

#[test]
fn one_line_past_the_bound_keeps_its_end() {
    let mut tail = OutputTail::new();
    let mut line = vec![b'a'; 10];
    line.extend(vec![b'z'; OUTPUT_TAIL_BYTES]);
    tail.push(true, &line);
    let taken = tail.take();
    assert_eq!(taken.dropped, 10);
    assert_eq!(taken.parts, vec![(true, vec![b'z'; OUTPUT_TAIL_BYTES])]);
}

#[test]
fn an_appended_hand_over_keeps_its_dropped_count() {
    let mut inner = OutputTail::new();
    inner.push(false, &vec![b'x'; OUTPUT_TAIL_BYTES + 1]);
    let mut outer = OutputTail::new();
    outer.append(inner.take());
    let taken = outer.take();
    assert_eq!(taken.dropped, 1);
    assert!(taken.dropped_notice().is_some());
    assert_eq!(TakenOutput::default().dropped_notice(), None);
}

#[test]
fn one_write_past_the_bound_keeps_its_last_whole_lines() {
    let mut tail = OutputTail::new();
    tail.push(false, b"held\n");
    let mut bytes = vec![b'a'; 100];
    bytes.push(b'\n');
    bytes.extend(vec![b'b'; OUTPUT_TAIL_BYTES - 1]);
    bytes.push(b'\n');
    tail.push(false, &bytes);
    let taken = tail.take();
    assert_eq!(taken.dropped, 5 + 101);
    let mut kept = vec![b'b'; OUTPUT_TAIL_BYTES - 1];
    kept.push(b'\n');
    assert_eq!(taken.parts, vec![(false, kept)]);
}

#[test]
fn one_write_cut_inside_a_line_drops_that_whole_line() {
    let mut tail = OutputTail::new();
    let mut bytes = vec![b'a'; 100];
    bytes.push(b'\n');
    bytes.extend(vec![b'b'; OUTPUT_TAIL_BYTES - 50]);
    bytes.push(b'\n');
    tail.push(true, &bytes);
    let taken = tail.take();
    assert_eq!(taken.dropped, 101);
    assert_eq!(taken.parts.len(), 1);
    assert_eq!(taken.parts[0].1.first(), Some(&b'b'));
}

#[test]
fn small_writes_to_one_long_open_line_keep_its_end() {
    let mut tail = OutputTail::new();
    tail.push(false, &vec![b'a'; OUTPUT_TAIL_BYTES]);
    for _ in 0..10_000 {
        tail.push(false, b"b");
    }
    let taken = tail.take();
    assert_eq!(taken.dropped, 10_000);
    let mut kept = vec![b'a'; OUTPUT_TAIL_BYTES - 10_000];
    kept.extend(vec![b'b'; 10_000]);
    assert_eq!(taken.parts, vec![(false, kept)]);
}

#[test]
fn streams_alternating_past_the_bound_keep_their_order() {
    let mut tail = OutputTail::new();
    for index in 0..OUTPUT_TAIL_BYTES {
        tail.push(index % 2 == 1, b"\n");
    }
    tail.push(false, b"o\n");
    tail.push(true, b"e\n");
    let taken = tail.take();
    assert_eq!(taken.dropped, 4);
    assert_eq!(taken.parts.len(), OUTPUT_TAIL_BYTES - 2);
    assert_eq!(taken.parts.first(), Some(&(false, b"\n".to_vec())));
    assert_eq!(taken.parts[taken.parts.len() - 2], (false, b"o\n".to_vec()));
    assert_eq!(taken.parts.last(), Some(&(true, b"e\n".to_vec())));
}
