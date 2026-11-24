// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! End-to-end test compiling and linking a minimal synthetic native library
//! (`tests/modules/test_lib/{TestLib.bn,TestLib.binding,test_lib.c}`) via
//! `bnc --library-path`.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const PROGRAM: &str = "\
IMPORT TestLib AS Lib\n\
FUNCTION Start() AS VOID\n\
    PRINT Lib.MathBox.Add(19, 23)\n\
END FUNCTION\n";

fn compile_and_archive(header: &Path, source: &Path, object: &Path, archive: &Path) {
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("generated bn_abi.h directory");
    let compiled_obj = Command::new(&cc_bin)
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(include)
        .arg(source)
        .arg("-o")
        .arg(object)
        .output()
        .expect("compile test_lib.c");
    assert!(
        compiled_obj.status.success(),
        "failed to compile test_lib.c: {}",
        String::from_utf8_lossy(&compiled_obj.stderr)
    );
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(archive)
        .arg(object)
        .output()
        .expect("archive test_lib.o");
    assert!(
        archived.status.success(),
        "failed to archive test_lib: {}",
        String::from_utf8_lossy(&archived.stderr)
    );
}

#[test]
fn bnc_links_a_synthetic_native_library_from_library_path() {
    let root = workspace_root();
    let header = root.join("target/debug/bn_abi.h");
    assert!(
        header.is_file(),
        "generated bn_abi.h is missing: {}",
        header.display()
    );
    let fixture_dir = root.join("tests/modules/test_lib");
    let directory = TestDir::new("synthetic-library-path").expect("create test directory");
    let modules_dir = directory.join("modules/bn");
    let lib_dir = directory.join("native_lib");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::create_dir_all(&lib_dir).expect("create native_lib");

    fs::copy(
        fixture_dir.join("TestLib.bn"),
        modules_dir.join("TestLib.bn"),
    )
    .expect("copy TestLib.bn");
    fs::copy(
        fixture_dir.join("TestLib.binding"),
        modules_dir.join("TestLib.binding"),
    )
    .expect("copy TestLib.binding");
    let main_bn = directory.join("main.bn");
    fs::write(&main_bn, PROGRAM).expect("write main.bn");

    let archive_name = if cfg!(windows) {
        "test_lib.lib"
    } else {
        "libtest_lib.a"
    };
    let object = directory.join("test_lib.o");
    let archive = lib_dir.join(archive_name);
    compile_and_archive(&header, &fixture_dir.join("test_lib.c"), &object, &archive);

    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut compile = bnc();
    compile
        .arg("--library-path")
        .arg(&lib_dir)
        .arg(&main_bn)
        .arg("-o")
        .arg(&artifact)
        .current_dir(directory.path());
    let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc --library-path");
    assert!(
        compiled.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let mut execute = Command::new(&artifact);
    execute.current_dir(directory.path());
    let output = run(&mut execute, None, TOOL_TIMEOUT).expect("run compiled program");
    assert!(
        output.status.success(),
        "program failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"42\n");
}
