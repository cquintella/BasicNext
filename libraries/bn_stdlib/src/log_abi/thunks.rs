// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Thunks for the log exports. The generator replaces this stub.

use std::ffi::c_char;

use bn_abi::thunk::{Entry, FieldKind};

/// The C layout of `Event`. The generator fills the fields.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct LogEvent {
    /// `service`.
    pub service: *const c_char,
    /// `request_id`.
    pub request_id: *const c_char,
    /// `route`.
    pub route: *const c_char,
    /// `user`.
    pub user: *const c_char,
    /// `detail`.
    pub detail: *const c_char,
    /// `code`.
    pub code: i64,
}

/// No thunk is registered until the generator runs.
#[must_use]
pub fn library_thunk(_symbol: &str) -> Option<&'static Entry> {
    None
}

/// No string-result thunk until the generator runs.
#[must_use]
pub fn string_result_thunk() -> Option<&'static Entry> {
    None
}

/// No handle-result thunk until the generator runs.
#[must_use]
pub fn handle_result_thunk() -> Option<&'static Entry> {
    None
}

/// Fields of `Event`, filled by the generator.
#[must_use]
pub fn log_event_fields() -> &'static [FieldKind] {
    &[]
}

/// Fields of `Apache`, filled by the generator.
#[must_use]
pub fn log_apache_fields() -> &'static [FieldKind] {
    &[]
}
