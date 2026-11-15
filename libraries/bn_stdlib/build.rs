// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Compiles the C probe used by the ABI fixture.

#![expect(clippy::expect_used, reason = "a build script fails the build")]
#![expect(clippy::panic, reason = "a build script fails the build")]

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest"));
    let abi_source = manifest.join("../../crates/bn_abi/src/lib.rs");
    println!("cargo:rerun-if-changed={}", abi_source.display());
    println!("cargo:rerun-if-changed=abi_c/probe.c");
    println!("cargo:rerun-if-changed=../../crates/bn_abi/header_gen.rs");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let profile = out
        .ancestors()
        .nth(3)
        .expect("target profile directory")
        .to_path_buf();
    let published = profile.join("bn_abi.h");
    if let Err(error) = fs::copy(&published, out.join("bn_abi.h")) {
        panic!(
            "generated header missing at {} ({error}); build bn_abi first",
            published.display()
        );
    }
    let archive_name = if cfg!(windows) {
        "bn_abi_c.lib"
    } else {
        "libbn_abi_c.a"
    };
    cc::Build::new()
        .file(manifest.join("abi_c/probe.c"))
        .include(&out)
        .warnings(true)
        .compile("bn_abi_c");
    fs::copy(out.join(archive_name), profile.join(archive_name)).expect("publish the C archive");
}
