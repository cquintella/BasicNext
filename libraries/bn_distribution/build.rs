// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Compiles the C probe used by the ABI fixture.

#![expect(clippy::expect_used, reason = "a build script fails the build")]
#![expect(clippy::panic, reason = "a build script fails the build")]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

include!("../../crates/bn_abi/header_gen.rs");

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest"));
    let abi_source = manifest.join("../../crates/bn_abi/src/lib.rs");
    let report_source = manifest.join("../../crates/bn_abi/src/report.rs");
    println!("cargo:rerun-if-changed={}", abi_source.display());
    println!("cargo:rerun-if-changed={}", report_source.display());
    println!("cargo:rerun-if-changed=abi_c/probe.c");
    println!("cargo:rerun-if-changed=../../crates/bn_abi/header_gen.rs");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let profile = out
        .ancestors()
        .nth(3)
        .expect("target profile directory")
        .to_path_buf();
    let lib_text = fs::read_to_string(&abi_source).expect("read crates/bn_abi/src/lib.rs");
    let report_text = fs::read_to_string(&report_source).expect("read crates/bn_abi/src/report.rs");
    let header = generate_header(&format!("{lib_text}\n{report_text}"));
    fs::write(out.join("bn_abi.h"), &header).expect("write bn_abi.h");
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
    probe_thunks(&manifest, &out);
    shapes(&manifest, &out, &profile);
}

/// The thunk of the C probe, generated from its descriptor and module.
fn probe_thunks(manifest: &Path, out: &Path) {
    let binding = manifest.join("fixtures/abi_c.binding");
    let source = manifest.join("fixtures/BNAbiC.bn");
    for path in [&binding, &source] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let code = bn_thunk_build::library_code(&bn_thunk_build::Library {
        binding: &binding,
        source: &source,
        callee: bn_thunk_build::Callee::C,
        prefix: "Probe",
        thunk_lookup: "abi_c_thunk",
        layout_lookup: "abi_c_struct_layout",
    })
    .unwrap_or_else(|error| panic!("probe thunks: {error}"));
    fs::write(out.join("abi_c_thunks.rs"), code).expect("write the probe thunks");
}

/// The shapes probe: its C archive, published for `bnc` under the descriptor's
/// archive name, and its thunks, generated from the descriptor and module.
fn shapes(manifest: &Path, out: &Path, profile: &Path) {
    let binding = manifest.join("fixtures/abi_shapes.binding");
    let source = manifest.join("fixtures/BNAbiShapes.bn");
    for path in [&binding, &source] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    println!("cargo:rerun-if-changed=abi_c/shapes.c");
    let archive_name = if cfg!(windows) {
        "bn_abi_shapes.lib"
    } else {
        "libbn_abi_shapes.a"
    };
    cc::Build::new()
        .file(manifest.join("abi_c/shapes.c"))
        .include(out)
        .warnings(true)
        .compile("bn_abi_shapes");
    fs::copy(out.join(archive_name), profile.join(archive_name))
        .expect("publish the shapes archive");
    let code = bn_thunk_build::library_code(&bn_thunk_build::Library {
        binding: &binding,
        source: &source,
        callee: bn_thunk_build::Callee::C,
        prefix: "Shapes",
        thunk_lookup: "abi_shapes_thunk",
        layout_lookup: "abi_shapes_struct_layout",
    })
    .unwrap_or_else(|error| panic!("shapes thunks: {error}"));
    fs::write(out.join("abi_shapes_thunks.rs"), code).expect("write the shapes thunks");
}
