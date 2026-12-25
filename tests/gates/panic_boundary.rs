// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Every `extern "C"` entry a native library or a runtime thread calls in the
//! host files of `bn_rt` and in `bn_interp` runs its body inside the panic
//! boundary (`bn_rt::ffi_boundary_abi::guarded`): a panic that reaches an
//! `extern "C"` frame aborts the process instead of failing the call.

use std::path::PathBuf;

use bn_duplication_gate::{Source, production_files, unguarded_extern_c};

/// The files whose `extern "C"` entries must enter the boundary.
const ENTRIES: &[&str] = &[
    "crates/bn_rt/src/host_abi.rs",
    "crates/bn_rt/src/host_table_abi.rs",
    "crates/bn_rt/src/net_abi",
    "crates/bn_interp/src",
];
/// The boundary every entry calls.
const BOUNDARY: &str = "guarded";

fn root() -> PathBuf {
    crate::support::gate_root()
}

#[test]
fn extern_c_entries_enter_the_panic_boundary() {
    let files = production_files(&root(), ENTRIES).expect("read the entry files");
    assert!(!files.is_empty(), "no entry file was read");
    let outside: Vec<String> = files
        .iter()
        .flat_map(|(path, text)| unguarded_extern_c(&Source::new("", path, text), BOUNDARY))
        .collect();
    assert!(
        outside.is_empty(),
        "gate rule PANIC-BOUNDARY: extern \"C\" entries outside the panic boundary (call `{BOUNDARY}` around the body): {outside:#?}"
    );
}
