// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Call-scoped error report. The body is the activity's implementation.

use std::os::raw::c_char;

use crate::{BN_OK, bn_ctx, bn_report};

/// Records `code` and the three texts on the report `ctx` points at.
#[allow(unsafe_code, reason = "C ABI export of bn_report_set")]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn bn_report_set(
    ctx: *const bn_ctx,
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) -> i32 {
    let _ = (ctx, code, operation, message, cause);
    BN_OK
}

/// Drops the texts of `report` and leaves it empty. A second call is a no-op.
pub fn bn_report_clear(report: *mut bn_report) {
    let _ = report;
}
