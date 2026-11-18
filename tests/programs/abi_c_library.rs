// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One library written in C calls `console_write` through `bn_ctx`. The
//! header it includes is generated. Both backends print the same line.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run, workspace_root};

const LINE: &str = "abi-c\n";
const HEADER_MARK: &str = "/* Generated from crates/bn_abi/src/lib.rs. Do not edit. */";
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const MODULE: &str = "\
EXPORT CLASS Probe\n\
    PUBLIC STATIC FUNCTION Write() AS VOID OR Error\n\
    END FUNCTION\n\
END CLASS\n";

const PROGRAM: &str = "\
IMPORT BNAbiC AS Abi\n\
FUNCTION Start() AS VOID\n\
    LET wrote AS VOID OR Error = Abi.Probe.Write()\n\
    IF wrote IS Error THEN\n\
        RETURN\n\
    END IF\n\
END FUNCTION\n";

fn header_path() -> PathBuf {
    workspace_root().join("target/debug/bn_abi.h")
}

fn probe_source() -> PathBuf {
    workspace_root().join("libraries/bn_distribution/abi_c/probe.c")
}

fn binding_text() -> String {
    fs::read_to_string(workspace_root().join("libraries/bn_distribution/fixtures/abi_c.binding"))
        .expect("read the C probe descriptor")
}

fn assert_generated_header(header: &Path) {
    assert!(
        header.is_file(),
        "generated bn_abi.h is missing: {}",
        header.display()
    );
    let text = fs::read_to_string(header).expect("read the generated header");
    assert!(
        text.starts_with(HEADER_MARK),
        "the header is not the generated file"
    );
    assert!(
        text.contains("bn_ctx") && text.contains("console_write"),
        "the header does not publish the context and console_write"
    );
    assert!(
        !workspace_root().join("crates/bn_abi/bn_abi.h").exists(),
        "bn_abi.h is a source file"
    );
    assert!(
        !workspace_root()
            .join("crates/bn_abi/include/bn_abi.h")
            .exists(),
        "bn_abi.h is a source file"
    );
}

fn assert_c_caller(source: &Path) {
    let text = fs::read_to_string(source).expect("read the C library");
    assert!(
        text.contains("#include \"bn_abi.h\""),
        "the C file does not include the generated header"
    );
    assert!(
        text.contains("ctx->host->console_write"),
        "the C file does not call console_write through bn_ctx"
    );
}

fn compile_probe(header: &Path, source: &Path, object: &Path) {
    let compiler = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("the header has a directory");
    let output = Command::new(&compiler)
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(include)
        .arg(source)
        .arg("-o")
        .arg(object)
        .output()
        .expect("compile the C library");
    assert!(
        output.status.success(),
        "the generated header did not compile the C library: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn program() -> TestDir {
    let directory = TestDir::new("abi-c").expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    fs::write(library.join("BNAbiC.bn"), MODULE).expect("write the module");
    fs::write(library.join("BNAbiC.binding"), binding_text()).expect("write the descriptor");
    directory
}

fn stdout_of(directory: &TestDir, backend: &str) -> Vec<u8> {
    let entry = directory.join("main.bn");
    let mut command = if backend == "bni" {
        let mut command = bni();
        command.arg("run").arg(&entry);
        command
    } else {
        let artifact = directory.join("program");
        let mut compile = bnc();
        compile
            .arg(&entry)
            .arg("-o")
            .arg(&artifact)
            .current_dir(directory.path());
        let compiled = run(&mut compile, None, TOOL_TIMEOUT).expect("run bnc");
        assert!(
            compiled.status.success(),
            "bnc: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Command::new(artifact)
    };
    command.current_dir(directory.path());
    let output = run(&mut command, None, TOOL_TIMEOUT).expect("run the program");
    assert!(
        output.status.success(),
        "{backend}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn a_c_library_prints_the_same_line_on_both_backends() {
    let header = header_path();
    assert_generated_header(&header);
    let source = probe_source();
    assert_c_caller(&source);
    let directory = program();
    compile_probe(&header, &source, &directory.join("probe.o"));
    let interpreted = stdout_of(&directory, "bni");
    let compiled = stdout_of(&directory, "bnc");
    assert_eq!(interpreted, LINE.as_bytes(), "bni");
    assert_eq!(compiled, interpreted, "bni and bnc differ");
}

#[test]
fn a_descriptor_named_archive_is_linked_from_the_configured_home() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = program();
    let root = directory.path();
    let source = root.join("generic.c");
    let object = root.join("generic.o");
    let archive_dir = root.join("share/bn/lib");
    fs::create_dir_all(&archive_dir).expect("create installed archive directory");
    let archive_name = if cfg!(windows) {
        "bn_generic_probe.lib"
    } else {
        "libbn_generic_probe.a"
    };
    let archive = archive_dir.join(archive_name);
    let text = fs::read_to_string(probe_source()).expect("read real C probe");
    fs::write(
        &source,
        text.replace("bn_abi_c_probe_write", "bn_generic_probe_write"),
    )
    .expect("write independently named probe");
    compile_probe(&header, &source, &object);
    let archived = Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("create native archive");
    assert!(
        archived.status.success(),
        "{}",
        String::from_utf8_lossy(&archived.stderr)
    );
    let binding = binding_text()
        .replace("archive\tbn_stdlib", "archive\tbn_generic_probe")
        .replace("bn_abi_c_probe_write", "bn_generic_probe_write");
    fs::write(root.join("modules/bn/BNAbiC.binding"), binding).expect("write descriptor");
    let artifact = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .env("BN_HOME", root)
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run(&mut Command::new(artifact), None, TOOL_TIMEOUT).expect("run native program");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, LINE.as_bytes());
}

#[test]
fn a_missing_descriptor_archive_reports_toolchain_unavailability() {
    let directory = program();
    let root = directory.path();
    let binding = binding_text()
        .replace("archive\tbn_stdlib", "archive\tbn_missing_archive")
        .replace("bn_abi_c_probe_write", "bn_missing_archive_write");
    fs::write(root.join("modules/bn/BNAbiC.binding"), binding).expect("write descriptor");
    let result = run(
        bnc()
            .env("BN_HOME", root)
            .env_remove("BN_MISSING_ARCHIVE_LIB")
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(root.join("program")),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "missing archive must be refused");
    assert!(stderr.contains("BUILD_TOOLCHAIN_UNAVAILABLE"), "{stderr}");
    assert!(stderr.contains("bn_missing_archive"), "{stderr}");
}

#[test]
fn an_unused_library_import_does_not_require_its_native_archive() {
    let directory = TestDir::new("unused-library-archive").expect("test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("library");
    fs::write(library.join("BNWeb.bn"), "EXPORT CLASS Web\nEND CLASS\n")
        .expect("write mock module");
    fs::write(
        library.join("BNWeb.binding"),
        "binding\t1\narchive\tbn_web\n",
    )
    .expect("write mock binding");
    let source = directory.join("main.bn");
    fs::write(
        &source,
        "IMPORT BNWeb AS Web\nFUNCTION Start() AS VOID\n    PRINT \"ok\"\nEND FUNCTION\n",
    )
    .expect("write source");
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let missing = directory.join("missing-web.lib");
    let result = run(
        bnc()
            .env("BN_HOME", directory.path())
            .env("BN_WEB_LIB", missing)
            .arg(&source)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = run(&mut Command::new(artifact), None, TOOL_TIMEOUT).expect("execute");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"ok\n");
}
