// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Call-scoped error report declarations and helpers.
//!
//! The host runtime (`bn_rt`) owns the `#[no_mangle]` definitions of
//! [`bn_report_set`] and [`bn_abi_verify_layout`] as well as the backing
//! storage for copied report strings. This crate declares the C ABI imports
//! only, so Rust `staticlib` and `cdylib` providers can depend on `bn_abi`
//! without embedding duplicate host-owned symbols.

use std::ffi::{CString, c_char};

use crate::bn_ctx;

#[allow(
    unsafe_code,
    reason = "C ABI: declares host-owned report and layout verifier imports supplied by bn_rt"
)]
unsafe extern "C" {
    /// Records `code` and the three texts on the report `ctx` points at.
    /// A null context or report writes nothing. A text without a terminator
    /// inside the bound writes nothing.
    pub fn bn_report_set(
        ctx: *const bn_ctx,
        code: i32,
        operation: *const c_char,
        message: *const c_char,
        cause: *const c_char,
    ) -> i32;

    /// Compares the C compiler's layout measurements (`sizeof`, `alignof` and
    /// every field `offsetof` of [`crate::bn_report`], [`crate::bn_host_v1`]
    /// and [`bn_ctx`]) against Rust's layout. On mismatch, records the
    /// differing field name on the report of `ctx` and returns
    /// [`crate::BN_LAYOUT_MISMATCH`].
    pub fn bn_abi_verify_layout(ctx: *const bn_ctx, c_values: *const u32, count: u32) -> i32;
}

/// Records a failure on the report of `ctx` from Rust text and returns `code`,
/// the status a library export returns. A text holding a NUL is cut at it; a
/// null context records nothing. Every static provider reports through this
/// one function, so `bni` and a compiled program read the same report.
#[must_use]
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI: calls host-owned bn_report_set with valid CString pointers"
)]
pub fn report_failure(
    ctx: *const bn_ctx,
    code: i32,
    operation: impl AsRef<str>,
    message: impl AsRef<str>,
    cause: impl AsRef<str>,
) -> i32 {
    let text = |value: &str| {
        let cut = value.split('\0').next().unwrap_or_default();
        CString::new(cut).unwrap_or_default()
    };
    let (operation, message, cause) = (
        text(operation.as_ref()),
        text(message.as_ref()),
        text(cause.as_ref()),
    );
    // SAFETY: `operation`, `message`, and `cause` are valid NUL-terminated
    // `CString` buffers alive for the duration of this call; `bn_report_set`
    // rejects a null `ctx` or null `(*ctx).report`.
    let _recorded = unsafe {
        bn_report_set(
            ctx,
            code,
            operation.as_ptr(),
            message.as_ptr(),
            cause.as_ptr(),
        )
    };
    code
}

/// Stops the program with the run-time diagnostic `id` (a member with the
/// `stop` result convention): records `id` on the report of `ctx` and returns
/// [`crate::BN_STOP`], the status the export returns. The host accepts only an
/// id the member's record declares.
#[must_use]
pub fn report_stop(ctx: *const bn_ctx, id: impl AsRef<str>) -> i32 {
    report_failure(ctx, crate::BN_STOP, "", id.as_ref(), "")
}

/// Returns `true` when `ctx` belongs to compiled machine code (`bnc`), whose
/// `POINTER TO T[]` regions carry an 8-byte ARC `ObjectId` header before `data`.
#[must_use]
#[allow(unsafe_code, reason = "C ABI context host pointer check")]
#[allow(
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI pointer checked non-null before dereference"
)]
pub fn has_machine_regions(ctx: *const bn_ctx) -> bool {
    if ctx.is_null() {
        return false;
    }
    // SAFETY: `ctx` was checked non-null and is borrowed for the duration of the call;
    // `bnc` initializes `host_context` to null whereas `bni` passes its host state pointer.
    unsafe { (*ctx).host_context.is_null() }
}
