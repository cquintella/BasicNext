// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `BNLog` `Error.Code` (`language/0.6/bnlog.md` "Errors"), as
//! `modules/bn/BNLog.bn` exports them.

pub const INVALID_ARGUMENT: i32 = 1;
pub(crate) const DUPLICATE: i32 = 2;
pub const LIMIT: i32 = 3;
pub const CLOSED: i32 = 4;
pub const IO_FAILED: i32 = 5;
pub const CAPABILITY_REQUIRED: i32 = 6;
pub const TIMEOUT: i32 = 7;
pub const UNAVAILABLE: i32 = 8;

/// Name and value of each constant, as `modules/bn/BNLog.bn` exports them.
pub const ALL: &[(&str, i32)] = &[
    ("INVALID_ARGUMENT", INVALID_ARGUMENT),
    ("DUPLICATE", DUPLICATE),
    ("LIMIT", LIMIT),
    ("CLOSED", CLOSED),
    ("IO_FAILED", IO_FAILED),
    ("CAPABILITY_REQUIRED", CAPABILITY_REQUIRED),
    ("TIMEOUT", TIMEOUT),
    ("UNAVAILABLE", UNAVAILABLE),
];
