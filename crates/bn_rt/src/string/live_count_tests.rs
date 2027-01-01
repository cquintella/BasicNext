// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::StripedCount;

#[test]
fn a_count_changed_by_many_threads_is_exact() {
    static COUNT: StripedCount = StripedCount::new();
    for _ in 0..3 {
        COUNT.add();
    }
    std::thread::scope(|scope| {
        for thread in 0..40 {
            scope.spawn(move || {
                for _ in 0..100 {
                    if thread % 2 == 0 {
                        COUNT.add();
                    } else {
                        COUNT.remove();
                    }
                }
            });
        }
    });
    assert_eq!(COUNT.total(), 3);
}
