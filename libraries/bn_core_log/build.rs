// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Generates this library's catalog (`catalog/`) with the generator the
//! core uses for its own.

#![expect(clippy::expect_used, reason = "a build script fails the build")]

fn main() {
    let manifest =
        std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    bn_catalog_build::generate(&manifest.join("catalog"));
    bn_catalog_build::generate_module_constants(&manifest.join("../../modules/bn/BNLog.bn"));
}
