// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Writes `bn_abi.h` from the records of `bn_abi_layout` and the functions of
//! `src/report.rs`.

#![expect(clippy::expect_used, reason = "a build script fails the build")]
#![expect(clippy::panic, reason = "a build script fails the build")]

use std::env;
use std::fs;
use std::path::PathBuf;

include!("header_gen.rs");

/// The source of the ABI records.
const RECORDS: &str = "../bn_abi_layout/src/lib.rs";

fn main() {
    println!("cargo:rerun-if-changed={RECORDS}");
    println!("cargo:rerun-if-changed=src/report.rs");
    println!("cargo:rerun-if-changed=header_gen.rs");
    let lib_source = fs::read_to_string(RECORDS).expect("read the ABI records");
    let report_source = fs::read_to_string("src/report.rs").expect("read src/report.rs");
    let source = format!("{lib_source}\n{report_source}");
    let header = generate_header(&source);
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("bn_abi.h"), &header).expect("write bn_abi.h");
    let profile = out
        .ancestors()
        .nth(3)
        .expect("target profile directory")
        .to_path_buf();
    fs::write(profile.join("bn_abi.h"), &header).expect("publish bn_abi.h");
}
