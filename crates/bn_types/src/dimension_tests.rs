// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;
use Dimension::{Computed, Fixed, Open};

#[test]
fn a_dimension_in_the_type_takes_only_that_length() {
    assert!(Fixed(2).accepts(Fixed(2)));
    for actual in [Fixed(3), Fixed(u64::MAX), Computed, Open] {
        assert!(!Fixed(2).accepts(actual), "{actual:?}");
    }
}

#[test]
fn a_dimension_left_to_run_time_takes_any() {
    for expected in [Computed, Open] {
        for actual in [Fixed(0), Fixed(u64::MAX), Computed, Open] {
            assert!(expected.accepts(actual), "{expected:?} {actual:?}");
        }
    }
}

#[test]
fn dimensions_go_one_by_one_and_a_rank_is_not_another() {
    assert!(dimensions_accept(&[Open, Fixed(3)], &[Computed, Fixed(3)]));
    assert!(!dimensions_accept(&[Open, Fixed(3)], &[Fixed(3), Open]));
    assert!(!dimensions_accept(&[Open], &[Fixed(2), Fixed(3)]));
    assert!(!dimensions_accept(&[Open, Open], &[Fixed(6)]));
}

#[test]
fn a_dimension_known_at_run_time_has_no_product_and_no_number() {
    assert_eq!(dimension_product(&[Fixed(2), Fixed(3)]), Some(6));
    assert_eq!(dimension_product(&[Fixed(2), Computed]), None);
    assert_eq!(dimension_product(&[Open]), None);
    assert_eq!(dimension_product(&[Fixed(u64::MAX), Fixed(2)]), None);
    assert_eq!(
        [Fixed(2), Computed, Open].map(Dimension::spelled),
        ["[2]", "[]", "[]"]
    );
}
