// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::Numbers;

/// The run the program stopped in has 2 frames.
const TAKEN: usize = 2;

/// A thread that did not come to a statement in time is read as it is, and may
/// have another depth when it is read again.
#[test]
fn a_thread_read_at_another_depth_takes_no_number_of_another_thread() {
    let mut numbers = Numbers::default();
    let shallow = numbers.innermost(7, 1, TAKEN);
    let other = numbers.innermost(8, 2, TAKEN);
    assert_eq!((shallow, other), (3, 4), "after the stopped run");

    let deeper = numbers.innermost(7, 3, TAKEN);
    let threads = |numbers: &Numbers, first: u64, depth: u64| {
        (first..first + depth)
            .map(|number| numbers.thread_of(number))
            .collect::<Vec<_>>()
    };
    let expected = (0..3).map(|index| Some((7, index))).collect::<Vec<_>>();
    assert_eq!(threads(&numbers, deeper, 3), expected, "its own frames");
    let expected = (0..2).map(|index| Some((8, index))).collect::<Vec<_>>();
    assert_eq!(threads(&numbers, other, 2), expected, "the other thread");
    assert_eq!(numbers.thread_of(shallow), None, "the number it had");
    assert_eq!(numbers.innermost(7, 3, TAKEN), deeper, "the same depth");
}
