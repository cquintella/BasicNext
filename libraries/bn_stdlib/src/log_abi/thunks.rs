// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Thunks generated from the log descriptor. Each one calls the export the
//! descriptor names. A `STRUCT` arrives as one pointer.

#![allow(
    unsafe_code,
    reason = "a thunk reads the STRUCT pointer the caller passed for this call"
)]

use std::ffi::c_char;

use bn_abi::BN_NULL_ARGUMENT;
use bn_abi::bn_ctx;
use bn_abi::thunk::{Argument, Entry, Failure, FieldKind, ResultShape, Value, Word};

fn rejected() -> Result<Value, Failure> {
    Err(Failure {
        status: BN_NULL_ARGUMENT,
    })
}

fn done(status: i32) -> Result<Value, Failure> {
    if status == 0 {
        Ok(Value::None)
    } else {
        Err(Failure { status })
    }
}

fn done_handle(status: i32, handle: u64) -> Result<Value, Failure> {
    if status == 0 {
        Ok(Value::Handle(handle))
    } else {
        Err(Failure { status })
    }
}

fn done_string(status: i32, text: *mut c_char) -> Result<Value, Failure> {
    if status == 0 {
        Ok(Value::String(text))
    } else {
        Err(Failure { status })
    }
}

include!(concat!(env!("OUT_DIR"), "/log_thunks.rs"));

/// The fields of a struct the log descriptor names, in declaration order.
#[must_use]
pub fn struct_layout(name: &str) -> Option<&'static [FieldKind]> {
    match name {
        "Event" => Some(log_event_fields()),
        "Apache" => Some(log_apache_fields()),
        _ => None,
    }
}
