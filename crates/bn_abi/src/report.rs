// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Call-scoped error report. The strings live in a table keyed by the report
//! address, so a library that overwrites its own buffer cannot change them.

use std::collections::HashMap;
use std::ffi::{CString, c_char};
use std::sync::{LazyLock, Mutex, PoisonError};

use crate::text::copy_terminated;
use crate::{BN_NULL_ARGUMENT, BN_OK, bn_ctx, bn_report};

struct OwnedReport {
    operation: CString,
    message: CString,
    cause: CString,
}

fn texts() -> std::sync::MutexGuard<'static, HashMap<usize, OwnedReport>> {
    static TEXTS: LazyLock<Mutex<HashMap<usize, OwnedReport>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    TEXTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Records `code` and the three texts on the report `ctx` points at.
/// A null context or report writes nothing. A text without a terminator
/// inside the bound writes nothing.
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI: the host passes the context and the report strings"
)]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn bn_report_set(
    ctx: *const bn_ctx,
    code: i32,
    operation: *const c_char,
    message: *const c_char,
    cause: *const c_char,
) -> i32 {
    if ctx.is_null() {
        return BN_NULL_ARGUMENT;
    }
    // SAFETY: `ctx` is non-null and the host keeps it alive for this call.
    let report = unsafe { (*ctx).report };
    if report.is_null() {
        return BN_NULL_ARGUMENT;
    }
    let operation = match copy_terminated(operation) {
        Ok(text) => text,
        Err(status) => return status,
    };
    let message = match copy_terminated(message) {
        Ok(text) => text,
        Err(status) => return status,
    };
    let cause = match copy_terminated(cause) {
        Ok(text) => text,
        Err(status) => return status,
    };
    let owned = OwnedReport {
        operation,
        message,
        cause,
    };
    // Pointers are taken before the move. Moving a `CString` keeps its buffer.
    store(report, code, &owned);
    drop(texts().insert(key(report), owned));
    BN_OK
}

/// Drops the texts of `report` and leaves it empty. A null pointer and a
/// second call are no-ops.
///
/// # Safety
///
/// If `report` is non-null, it must be valid for writes and properly aligned.
#[allow(unsafe_code, reason = "the host passes the report it owns")]
pub unsafe fn bn_report_clear(report: *mut bn_report) {
    if report.is_null() {
        return;
    }
    // SAFETY: `report` is non-null. The caller guarantees it is valid for writes.
    let slot = unsafe { &mut *report };
    *slot = bn_report::empty();
    drop(texts().remove(&key(report)));
}

/// Records a failure on the report of `ctx` from Rust text and returns `code`,
/// the status a library export returns. A text holding a NUL is cut at it; a
/// null context records nothing. Every library reports through this one
/// function, so `bni` and a compiled program read the same report.
#[must_use]
pub fn report_failure(
    ctx: *const bn_ctx,
    code: i32,
    operation: &str,
    message: &str,
    cause: &str,
) -> i32 {
    let text = |value: &str| {
        let cut = value.split('\0').next().unwrap_or_default();
        CString::new(cut).unwrap_or_default()
    };
    let (operation, message, cause) = (text(operation), text(message), text(cause));
    let _recorded = bn_report_set(
        ctx,
        code,
        operation.as_ptr(),
        message.as_ptr(),
        cause.as_ptr(),
    );
    code
}

/// Stops the program with the run-time diagnostic `id` (a member with the
/// `stop` result convention): records `id` on the report of `ctx` and returns
/// [`crate::BN_STOP`], the status the export returns. The host accepts only an
/// id the member's record declares.
#[must_use]
pub fn report_stop(ctx: *const bn_ctx, id: &str) -> i32 {
    report_failure(ctx, crate::BN_STOP, "", id, "")
}

/// Compares the C compiler's layout measurements (`sizeof`, `alignof` and
/// every field `offsetof` of [`bn_report`], [`crate::bn_host_v1`] and
/// [`bn_ctx`]) against Rust's layout. On mismatch, records the differing field
/// name on the report of `ctx` and returns [`crate::BN_LAYOUT_MISMATCH`].
#[allow(
    unsafe_code,
    clippy::not_unsafe_ptr_arg_deref,
    reason = "C ABI: the C probe passes its layout array to compare with Rust"
)]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn bn_abi_verify_layout(
    ctx: *const bn_ctx,
    c_values: *const u32,
    count: u32,
) -> i32 {
    if c_values.is_null() || !c_values.is_aligned() {
        return BN_NULL_ARGUMENT;
    }
    let bounded = usize::try_from(count)
        .unwrap_or(crate::MAX_LAYOUT_METRICS)
        .min(crate::MAX_LAYOUT_METRICS);
    // SAFETY: `c_values` is non-null and the C caller supplies `count` `u32` slots.
    let slice = unsafe { std::slice::from_raw_parts(c_values, bounded) };
    if let Some(mismatch) = crate::first_layout_mismatch(slice) {
        return report_failure(
            ctx,
            crate::BN_LAYOUT_MISMATCH,
            "bn_abi_verify_layout",
            &mismatch,
            "",
        );
    }
    if usize::try_from(count).unwrap_or(usize::MAX) != crate::ABI_LAYOUT_METRICS.len() {
        let rust_len = crate::ABI_LAYOUT_METRICS.len();
        let mismatch = format!("bn_abi.layout_count:{count}!={rust_len}");
        return report_failure(
            ctx,
            crate::BN_LAYOUT_MISMATCH,
            "bn_abi_verify_layout",
            &mismatch,
            "",
        );
    }
    BN_OK
}

fn key(report: *mut bn_report) -> usize {
    report.addr()
}

/// Writes `owned` into `report`. The buffers stay valid after `owned` is moved
/// into the table.
#[allow(
    unsafe_code,
    reason = "stores the copied pointers into the host report"
)]
fn store(report: *mut bn_report, code: i32, owned: &OwnedReport) {
    // SAFETY: `bn_report_set` checked that `report` is non-null.
    let slot = unsafe { &mut *report };
    slot.code = code;
    slot.operation = owned.operation.as_ptr().cast_mut();
    slot.message = owned.message.as_ptr().cast_mut();
    slot.cause = owned.cause.as_ptr().cast_mut();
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
