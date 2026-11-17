#![allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI exports validate nullable out-pointers.
#![allow(clippy::single_match_else)]
#![allow(clippy::cast_precision_loss)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::must_use_candidate)]
// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native C ABI and shared runtime modules for Basic Next `BN*` libraries
//! (`BNCrypto`, `BNData`, `BNDispatch`, `BNFfi`, `BNJson`, `BNLog`, `BNMath`,
//! `BNSqlite`), isolated from the language core (`crates/bn_rt`).

#![allow(
    unreachable_pub,
    clippy::allow_attributes_without_reason,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    clippy::expect_used,
    clippy::panic,
    reason = "DEC-55: native"
)]

pub use bn_rt::*;

pub mod counted;
pub use counted::{Counted, Release};
mod abi_c;
mod dispatch_abi;
pub mod dispatch_error;
pub mod dispatch_sync;
mod dispatch_sync_abi;
#[cfg(feature = "ffi")]
pub mod ffi;
#[cfg(feature = "ffi")]
pub(crate) mod ffi_abi;
#[cfg(feature = "ffi")]
pub(crate) mod ffi_loader;
#[cfg(all(test, feature = "ffi"))]
mod ffi_tests;

pub use abi_c::{
    abi_c_binding_path, abi_c_binding_text, abi_c_library_name, abi_c_struct_layout, abi_c_thunk,
};
mod math;
mod math_abi;
mod math_vector_abi;
mod stats;

pub use dispatch_abi::*;
pub use dispatch_sync_abi::*;
pub use math_abi::*;
pub use stats::{Reduction, reduce};
