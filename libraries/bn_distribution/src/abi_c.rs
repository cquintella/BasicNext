// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The C conformance probe: one export whose body is `abi_c/probe.c`, served by the
//! thunk the shared generator writes from its descriptor.

#![allow(
    unsafe_code,
    reason = "the generated thunk calls the C probe linked into this archive"
)]

const BINDING: &str = include_str!("../fixtures/abi_c.binding");

/// The module name a program imports.
#[must_use]
pub fn abi_c_library_name() -> &'static str {
    bn_catalog::text("modules", "module.abi_c")
}

/// The descriptor path a host reports when the probe thunk does not match.
#[must_use]
pub fn abi_c_binding_path() -> &'static str {
    bn_catalog::text("modules", "binding.abi_c")
}

/// The descriptor the probe provider loads.
#[must_use]
pub fn abi_c_binding_text() -> &'static str {
    BINDING
}

include!(concat!(env!("OUT_DIR"), "/abi_c_thunks.rs"));
