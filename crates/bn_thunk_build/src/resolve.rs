// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Delegates `binding 2` resolution to `bn_frontend` so build-time thunk
//! generation and compilation share one canonical resolver and `bn-interface-1`
//! hash.

use bn_ir::binding::BindingTable;

use crate::module::ModuleSource;

/// Resolves `raw` against `module`, deriving handle destroy symbols, member
/// bindings, and the `bn-interface-1` hash.
///
/// # Errors
///
/// Returns a message when a descriptor override does not match `module` or a
/// signature uses an unsupported ABI type.
pub fn resolve_table(module: &ModuleSource, raw: BindingTable) -> Result<BindingTable, String> {
    module.resolve_binding(raw)
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod str_construct_1_tests;
