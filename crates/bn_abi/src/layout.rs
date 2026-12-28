// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Boundary layout metrics (`sizeof`, `alignof` and field `offsetof`) for
//! [`bn_report`], [`bn_host_v1`] and [`bn_ctx`], compared with the C compiler's
//! measurements from the generated `bn_abi.h`.

use std::mem::{align_of, offset_of, size_of};

use crate::{bn_ctx, bn_host_v1, bn_library_info, bn_report};

/// Status returned when a C layout measurement disagrees with Rust.
pub const BN_LAYOUT_MISMATCH: i32 = 4;

/// Upper bound on the number of layout slots read from a C caller.
pub const MAX_LAYOUT_METRICS: usize = 64;

/// One record or field layout measurement on the Rust side of the C ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AbiLayoutMetric {
    pub name: &'static str,
    pub bytes: u32,
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "ABI record sizes, alignments and field offsets are a few words, far below u32::MAX"
)]
const fn metric(name: &'static str, bytes: usize) -> AbiLayoutMetric {
    AbiLayoutMetric {
        name,
        bytes: bytes as u32,
    }
}

/// Canonical layout table in the exact order `header_gen.rs` emits
/// `BN_ABI_C_LAYOUT_VALUES` into `bn_abi.h`.
pub const ABI_LAYOUT_METRICS: &[AbiLayoutMetric] = &[
    metric("bn_report.sizeof", size_of::<bn_report>()),
    metric("bn_report.alignof", align_of::<bn_report>()),
    metric("bn_report.code", offset_of!(bn_report, code)),
    metric("bn_report.operation", offset_of!(bn_report, operation)),
    metric("bn_report.message", offset_of!(bn_report, message)),
    metric("bn_report.cause", offset_of!(bn_report, cause)),
    metric("bn_report.domain", offset_of!(bn_report, domain)),
    metric("bn_library_info.sizeof", size_of::<bn_library_info>()),
    metric("bn_library_info.alignof", align_of::<bn_library_info>()),
    metric(
        "bn_library_info.abi_version",
        offset_of!(bn_library_info, abi_version),
    ),
    metric(
        "bn_library_info.interface_hash",
        offset_of!(bn_library_info, interface_hash),
    ),
    metric("bn_host_v1.sizeof", size_of::<bn_host_v1>()),
    metric("bn_host_v1.alignof", align_of::<bn_host_v1>()),
    metric(
        "bn_host_v1.abi_version",
        offset_of!(bn_host_v1, abi_version),
    ),
    metric("bn_host_v1.size", offset_of!(bn_host_v1, size)),
    metric("bn_host_v1.allows", offset_of!(bn_host_v1, allows)),
    metric(
        "bn_host_v1.console_write",
        offset_of!(bn_host_v1, console_write),
    ),
    metric(
        "bn_host_v1.console_flush",
        offset_of!(bn_host_v1, console_flush),
    ),
    metric(
        "bn_host_v1.file_open_append",
        offset_of!(bn_host_v1, file_open_append),
    ),
    metric("bn_host_v1.file_write", offset_of!(bn_host_v1, file_write)),
    metric("bn_host_v1.file_close", offset_of!(bn_host_v1, file_close)),
    metric(
        "bn_host_v1.timestamp_ms",
        offset_of!(bn_host_v1, timestamp_ms),
    ),
    metric("bn_host_v1.invoke", offset_of!(bn_host_v1, invoke)),
    metric(
        "bn_host_v1.arc_register",
        offset_of!(bn_host_v1, arc_register),
    ),
    metric(
        "bn_host_v1.arc_resolve",
        offset_of!(bn_host_v1, arc_resolve),
    ),
    metric("bn_host_v1.arc_retain", offset_of!(bn_host_v1, arc_retain)),
    metric(
        "bn_host_v1.arc_release",
        offset_of!(bn_host_v1, arc_release),
    ),
    metric(
        "bn_host_v1.string_bytes",
        offset_of!(bn_host_v1, string_bytes),
    ),
    metric("bn_host_v1.string_new", offset_of!(bn_host_v1, string_new)),
    metric(
        "bn_host_v1.string_release",
        offset_of!(bn_host_v1, string_release),
    ),
    metric("bn_host_v1.file_open", offset_of!(bn_host_v1, file_open)),
    metric("bn_host_v1.file_read", offset_of!(bn_host_v1, file_read)),
    metric(
        "bn_host_v1.file_create_private",
        offset_of!(bn_host_v1, file_create_private),
    ),
    metric(
        "bn_host_v1.file_discard",
        offset_of!(bn_host_v1, file_discard),
    ),
    metric(
        "bn_host_v1.path_authorize",
        offset_of!(bn_host_v1, path_authorize),
    ),
    metric("bn_host_v1.file_seek", offset_of!(bn_host_v1, file_seek)),
    metric(
        "bn_host_v1.dir_create_all",
        offset_of!(bn_host_v1, dir_create_all),
    ),
    metric(
        "bn_host_v1.file_create_staged",
        offset_of!(bn_host_v1, file_create_staged),
    ),
    metric("bn_host_v1.ffi_path", offset_of!(bn_host_v1, ffi_path)),
    metric(
        "bn_host_v1.copy_at_end",
        offset_of!(bn_host_v1, copy_at_end),
    ),
    metric(
        "bn_host_v1.program_directory",
        offset_of!(bn_host_v1, program_directory),
    ),
    metric(
        "bn_host_v1.socket_reserve",
        offset_of!(bn_host_v1, socket_reserve),
    ),
    metric(
        "bn_host_v1.socket_release",
        offset_of!(bn_host_v1, socket_release),
    ),
    metric(
        "bn_host_v1.borrowed_region_id",
        offset_of!(bn_host_v1, borrowed_region_id),
    ),
    metric("bn_ctx.sizeof", size_of::<bn_ctx>()),
    metric("bn_ctx.alignof", align_of::<bn_ctx>()),
    metric("bn_ctx.abi_version", offset_of!(bn_ctx, abi_version)),
    metric("bn_ctx.size", offset_of!(bn_ctx, size)),
    metric("bn_ctx.host", offset_of!(bn_ctx, host)),
    metric("bn_ctx.host_context", offset_of!(bn_ctx, host_context)),
    metric("bn_ctx.copy", offset_of!(bn_ctx, copy)),
    metric("bn_ctx.report", offset_of!(bn_ctx, report)),
];

/// Compares a C compiler's layout table with [`ABI_LAYOUT_METRICS`] and returns
/// the first mismatching metric name and byte values, or `None` when every
/// entry matches.
#[must_use]
pub fn first_layout_mismatch(c_values: &[u32]) -> Option<String> {
    for (expected, &c_bytes) in ABI_LAYOUT_METRICS.iter().zip(c_values.iter()) {
        if c_bytes != expected.bytes {
            let name = expected.name;
            let rust_bytes = expected.bytes;
            return Some(format!("{name}:{c_bytes}!={rust_bytes}"));
        }
    }
    if c_values.len() != ABI_LAYOUT_METRICS.len() {
        let c_len = c_values.len();
        let rust_len = ABI_LAYOUT_METRICS.len();
        let missing_name = ABI_LAYOUT_METRICS
            .get(c_len)
            .map_or("bn_abi.layout_count", |entry| entry.name);
        return Some(format!("{missing_name}:{c_len}!={rust_len}"));
    }
    None
}
