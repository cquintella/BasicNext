// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The C ABI a Basic Next library links against.
//!
//! A library receives a [`bn_ctx`] for the call and nothing else. The host
//! owns the context and the [`bn_report`] it points at. Text recorded with
//! [`bn_report_set`] is copied; the library's pointers are not kept.

mod layout;
mod report;
mod text;
pub mod thunk;

pub use bn_abi_layout::*;
pub use layout::{
    ABI_LAYOUT_METRICS, AbiLayoutMetric, BN_LAYOUT_MISMATCH, MAX_LAYOUT_METRICS,
    first_layout_mismatch,
};

pub use report::{
    bn_abi_verify_layout, bn_report_set, has_machine_regions, report_failure, report_stop,
};
pub use text::{
    bounded_bytes, bounded_non_empty_text, bounded_static_str, bounded_text, copy_terminated,
    report_prefix, string_slice, transfer_slice, transfer_slice_mut,
};

/// Public C runtime and ABI symbols a static provider may import at the C boundary.
pub const SDK_PUBLIC_CORE_IMPORTS: &[&str] = &[
    "bn_abi_verify_layout",
    "bn_report_set",
    "bn_rt_cstr_copy",
    "bn_rt_file_read_all",
    "bn_rt_str_len",
    "bn_rt_str_live_count",
    "bn_rt_str_release",
];

#[cfg(test)]
mod lib_tests;
