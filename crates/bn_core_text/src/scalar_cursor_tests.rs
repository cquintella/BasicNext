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
