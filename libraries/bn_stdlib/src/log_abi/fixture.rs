// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Crossing fixtures for the generated thunks: one `STRING OR Error` and one
//! handle `OR Error`. `fail` records code 1. A successful handle is 42.

#![allow(
    unsafe_code,
    reason = "the fixture writes the out-parameter the thunk allocated for this call"
)]

use std::ffi::{CString, c_char};

use bn_abi::{BN_NULL_ARGUMENT, BN_OK, bn_ctx, bn_report_set};

const FAILURE_CODE: i32 = 1;
const MADE_HANDLE: u64 = 42;
const FAIL_TEXT: &str = "fail";

fn report(ctx: *const bn_ctx) -> i32 {
    let Ok(operation) = CString::new("echo") else {
        return BN_NULL_ARGUMENT;
    };
    let Ok(message) = CString::new("failed") else {
        return BN_NULL_ARGUMENT;
    };
    let Ok(cause) = CString::new("") else {
        return BN_NULL_ARGUMENT;
    };
    if bn_report_set(
        ctx,
        FAILURE_CODE,
        operation.as_ptr(),
        message.as_ptr(),
        cause.as_ptr(),
    ) != BN_OK
    {
        return BN_NULL_ARGUMENT;
    }
    FAILURE_CODE
}

fn payload(text: *const c_char) -> String {
    crate::string::string_text(text).unwrap_or_default()
}

/// Copies the STRING, or records a failure when the text is `fail`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_stdlib_fixture_echo(
    ctx: *const bn_ctx,
    text: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    if out.is_null() {
        return BN_NULL_ARGUMENT;
    }
    let payload = payload(text);
    if payload == FAIL_TEXT {
        return report(ctx);
    }
    let copy = crate::string::c_string_from_bytes(payload.as_bytes());
    // SAFETY: `out` is non-null and is the thunk's writable slot.
    unsafe { out.write(copy) };
    BN_OK
}

/// Returns handle 42, or records a failure when the text is `fail`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_stdlib_fixture_handle(
    ctx: *const bn_ctx,
    text: *const c_char,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return BN_NULL_ARGUMENT;
    }
    if payload(text) == FAIL_TEXT {
        return report(ctx);
    }
    // SAFETY: `out` is non-null and is the thunk's writable slot.
    unsafe { out.write(MADE_HANDLE) };
    BN_OK
}
