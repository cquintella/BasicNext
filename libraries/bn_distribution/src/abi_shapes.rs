// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The shapes probe: one C export per thunk shape (`abi_c/shapes.c`), served
//! by thunks the shared generator writes from its descriptor and module.

#![allow(
    unsafe_code,
    reason = "the generated thunks call the C probe linked into this archive"
)]

const BINDING: &str = include_str!("../fixtures/abi_shapes.binding");

/// The module name a program imports.
#[must_use]
pub fn abi_shapes_library_name() -> &'static str {
    bn_catalog::text("modules", "module.abi_shapes")
}

/// The descriptor path a host reports when a thunk does not match.
#[must_use]
pub fn abi_shapes_binding_path() -> &'static str {
    bn_catalog::text("modules", "binding.abi_shapes")
}

/// The descriptor the probe provider loads.
#[must_use]
pub fn abi_shapes_binding_text() -> &'static str {
    BINDING
}

include!(concat!(env!("OUT_DIR"), "/abi_shapes_thunks.rs"));
