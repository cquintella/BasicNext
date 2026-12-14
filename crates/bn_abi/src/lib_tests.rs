// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::{REPORT_FALLBACK_CODE, error_code};

#[test]
fn error_code_preserves_positive_codes_and_maps_non_positive_to_fallback() {
    assert_eq!(error_code(1), 1);
    assert_eq!(error_code(5), 5);
    assert_eq!(error_code(32), 32);
    assert_eq!(error_code(i32::MAX), i32::MAX);

    assert_eq!(error_code(0), REPORT_FALLBACK_CODE);
    assert_eq!(error_code(-1), REPORT_FALLBACK_CODE);
    assert_eq!(error_code(-6), REPORT_FALLBACK_CODE);
    assert_eq!(error_code(i32::MIN), REPORT_FALLBACK_CODE);
}
