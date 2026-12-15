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

use super::support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const PROGRAM: &str = "\
IMPORT TestLib AS Lib\n\
FUNCTION Start() AS VOID\n\
    PRINT Lib.MathBox.Add(19, 23)\n\
END FUNCTION\n";

fn compile_and_archive(header: &Path, sources: &[&Path], work_dir: &Path, archive: &Path) {
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("generated bn_abi.h directory");
    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = work_dir.join(format!("obj_{index}.o"));
        let compiled_obj = Command::new(&cc_bin)
            .args(["-Wall", "-Werror", "-c"])
            .arg("-I")
            .arg(include)
            .arg(source)
            .arg("-o")
            .arg(&object)
            .output()
            .expect("compile test_lib source");
        assert!(
            compiled_obj.status.success(),
            "failed to compile {}: {}",
            source.display(),
            String::from_utf8_lossy(&compiled_obj.stderr)
        );
        objects.push(object);
    }
    let mut ar = Command::new("llvm-ar");
    ar.arg("crs").arg(archive);
    for object in &objects {
        ar.arg(object);
    }
    let archived = ar.output().expect("archive test_lib objects");
    assert!(
        archived.status.success(),
        "failed to archive test_lib: {}",
        String::from_utf8_lossy(&archived.stderr)
    );
}

fn write_test_lib_info_c(path: &Path) {
    let mut table = bn_ir::binding::BindingTable {
        version: bn_ir::binding::BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "test_lib".to_owned(),
        ..bn_ir::binding::BindingTable::default()
    };
    table.members.insert(
        "MathBox.Add".to_owned(),
        bn_ir::binding::MemberBinding::Native(bn_ir::binding::NativeBinding {
            symbol: "bn_test_lib_add".to_owned(),
            parameters: vec![
                bn_ir::binding::AbiType::Int64,
                bn_ir::binding::AbiType::Int64,
            ],
            result: bn_ir::binding::ResultConvention::Value(bn_ir::binding::AbiType::Int64),
            receiver: bn_ir::binding::Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    let bytes = hash
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let info_c = format!(
        "#include \"bn_abi.h\"\nconst bn_library_info bn_test_lib_library_info = {{ 0u, {{{bytes}}} }};\n"
    );
    fs::write(path, info_c).expect("write test_lib_info.c");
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
    let info_c = directory.join("test_lib_info.c");
    write_test_lib_info_c(&info_c);
    let archive = lib_dir.join(archive_name);
    let test_lib_c = fixture_dir.join("test_lib.c");
    compile_and_archive(
        &header,
        &[test_lib_c.as_path(), info_c.as_path()],
        directory.path(),
        &archive,
    );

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

/// The archive `bni check` and the `bnc` pre-check verify is the one `bnc`
/// links: an archive found only in a build root (`CARGO_TARGET_DIR`) whose
/// `bn_test_lib_library_info` disagrees with the binding is refused with
/// `BINDING_INVALID` on both backends, before anything is linked.
#[test]
fn archive_search_an_archive_in_a_build_root_is_checked_before_it_is_linked() {
    let root = workspace_root();
    let header = root.join("target/debug/bn_abi.h");
    assert!(
        header.is_file(),
        "generated bn_abi.h is missing: {}",
        header.display()
    );
    let fixture_dir = root.join("tests/modules/test_lib");
    let directory = TestDir::new("archive-in-build-root").expect("create test directory");
    let modules_dir = directory.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    for file in ["TestLib.bn", "TestLib.binding"] {
        fs::copy(fixture_dir.join(file), modules_dir.join(file)).expect("copy the TestLib fixture");
    }
    let main_bn = directory.join("main.bn");
    fs::write(&main_bn, PROGRAM).expect("write main.bn");
    // A library info whose interface hash is all zeros: not the binding's.
    let info_c = directory.join("test_lib_info.c");
    fs::write(
        &info_c,
        "#include \"bn_abi.h\"\nconst bn_library_info bn_test_lib_library_info = { 0u, {0} };\n",
    )
    .expect("write test_lib_info.c");
    let target_root = directory.join("build-root");
    let profile_dir = target_root.join("debug");
    fs::create_dir_all(&profile_dir).expect("create build-root/debug");
    let archive_name = if cfg!(windows) {
        "test_lib.lib"
    } else {
        "libtest_lib.a"
    };
    let test_lib_c = fixture_dir.join("test_lib.c");
    compile_and_archive(
        &header,
        &[test_lib_c.as_path(), info_c.as_path()],
        directory.path(),
        &profile_dir.join(archive_name),
    );
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for (backend, mut command) in [
        ("bni", {
            let mut command = bni();
            command.arg("check").arg(&main_bn);
            command
        }),
        ("bnc", {
            let mut command = bnc();
            command.arg(&main_bn).arg("-o").arg(&artifact);
            command
        }),
    ] {
        command
            .env("CARGO_TARGET_DIR", &target_root)
            .current_dir(directory.path());
        let mut output = run(&mut command, None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run {backend}: {error}"));
        output.accept_expected_status();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{backend}: {stderr}");
        assert!(stderr.contains("BINDING_INVALID"), "{backend}: {stderr}");
        assert!(stderr.contains("TestLib.binding"), "{backend}: {stderr}");
    }
    assert!(!artifact.exists(), "bnc wrote no artifact");
}
