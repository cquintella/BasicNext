// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A library's binding descriptor (`<Module>.binding`, beside its `.bn`) is
//! found wherever the module is found, its record reaches the resolved
//! library callee in the IR, and a descriptor that cannot be read stops
//! `bni` and `bnc` with `BINDING_INVALID`, naming the file and the line.
//!
//! Each test builds its own standard library: a copy of `modules/bn` in a
//! `modules/bn` directory above the entry file, the first root the module
//! search finds, so the planted descriptor is the one the tools read.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bn_frontend::{frontend_session::FrontendSession, prepare::prepare};
use bn_ir::binding::{
    AbiType, BindingTable, MemberBinding, NativeBinding, Receiver, ResultConvention,
};
use bn_ir::callee::{Callee, CalleeTable};
use bn_ir::{Constant, Instruction, Module};

use super::support::{TestDir, bnc, bni, run};

const PROGRAM: &str = "IMPORT TestLib AS Web

FUNCTION Start() AS VOID
    LET response AS Web.Response = NEW Web.Response()
    LET set AS VOID OR Error = response.SetStatus(201)
    IF set IS Error THEN
        STOP 1
    END IF
    PRINT response.Status()
END FUNCTION
";

const PLANTED: &str =
    "binding\t2\narchive\ttest_lib\nsymbol\tResponse.SetStatus\tplanted_set_status\n";

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const NATIVE_MODULE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle
EXPORT CLASS Response EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Status() AS INTEGER
    END FUNCTION
    PUBLIC FUNCTION SetStatus(status AS INTEGER) AS VOID OR Error
    END FUNCTION
END CLASS
";

const PLAIN_MODULE: &str = "\
EXPORT CLASS Response
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Status() AS INTEGER
        RETURN 200
    END FUNCTION
    PUBLIC FUNCTION SetStatus(status AS INTEGER) AS VOID OR Error
        RETURN
    END FUNCTION
END CLASS
";

/// A scratch program whose standard library is a copy of `modules/bn`.
fn program_with_library_module(label: &str, module_source: &str) -> TestDir {
    let directory = TestDir::new(label).expect("create a test directory");
    let library = directory.join("modules/bn");
    fs::create_dir_all(&library).expect("create the library directory");
    for entry in fs::read_dir("modules/bn").expect("read modules/bn") {
        let path = entry.expect("library entry").path();
        if path.extension().is_some_and(|extension| extension == "bn") {
            let name = path.file_name().expect("a module file name");
            fs::copy(&path, library.join(name)).expect("copy a library module");
        }
    }
    fs::write(library.join("TestLib.bn"), module_source).expect("write mock TestLib.bn");
    fs::write(directory.join("main.bn"), PROGRAM).expect("write the program");
    directory
}

fn program_with_library(label: &str) -> TestDir {
    program_with_library_module(label, NATIVE_MODULE)
}

fn descriptor_path(directory: &TestDir) -> std::path::PathBuf {
    directory.join("modules/bn/TestLib.binding")
}

fn lowered(entry: &Path) -> Module {
    let mut session = FrontendSession::default();
    prepare(
        entry,
        &mut session,
        &std::collections::BTreeMap::default(),
        &[],
    )
    .unwrap_or_else(|error| panic!("the program lowers: {:?}", error.diagnostic()))
    .validated
    .into_module()
}

/// The resolved callee of the first call whose spelling ends with `suffix`.
fn library_callee(module: &Module, suffix: &str) -> Callee {
    let table = CalleeTable::new(module);
    module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Constant {
                value: Constant::Function(name),
                ..
            } if name.ends_with(suffix) => table.callee(name).cloned(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the program calls `{suffix}`"))
}

#[test]
fn binding_carried_into_the_ir_from_the_file_beside_the_module() {
    let directory = program_with_library("binding-carried");
    fs::write(descriptor_path(&directory), PLANTED).expect("plant a descriptor");
    let module = lowered(&directory.join("main.bn"));

    let Callee::Library {
        module: library,
        member,
        binding,
        ..
    } = library_callee(&module, ".Response.SetStatus")
    else {
        panic!("Response.SetStatus is a library member");
    };
    assert_eq!(member, "Response.SetStatus");
    assert_eq!(
        binding,
        Some(MemberBinding::Native(NativeBinding {
            symbol: "planted_set_status".to_owned(),
            parameters: vec![AbiType::Int32],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Instance,
            stops: Vec::new(),
            declared_parameters: vec![String::new()],
            declared_result: String::new(),
        })),
        "the record of the planted file, not a table compiled into a crate"
    );
    let table: &Arc<BindingTable> = module
        .library_bindings
        .get(&library)
        .expect("the library's table is in the module");
    assert_eq!(table.archive, "test_lib");

    let Callee::Library { binding, .. } = library_callee(&module, ".Response.Status") else {
        panic!("Response.Status is a library member");
    };
    assert_eq!(
        binding,
        Some(MemberBinding::Native(NativeBinding {
            symbol: "bn_test_lib_response_status".to_owned(),
            parameters: Vec::new(),
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Instance,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        })),
        "an unlisted bodyless member derives its canonical symbol and ABI shape"
    );
}

#[test]
fn binding_carried_nothing_when_the_library_ships_no_descriptor() {
    let directory = program_with_library_module("binding-absent", PLAIN_MODULE);
    let module = lowered(&directory.join("main.bn"));
    assert!(module.library_bindings.is_empty());
    assert!(module.library_modules.is_empty());
    // A library is known by its descriptor alone (the core names no library):
    // without one, `BNWeb` is an ordinary module and its member runs its body.
    let callee = library_callee(&module, ".Response.SetStatus");
    assert!(
        matches!(callee, Callee::Function { .. }),
        "Response.SetStatus is the module's own function: {callee:?}"
    );
}

/// `bni check` and `bnc` both stop with `BINDING_INVALID`, naming the
/// descriptor and `fragment` (the line or the cause).
fn assert_refused_on_both_backends(directory: &TestDir, fragment: &str) {
    let entry = directory.join("main.bn");
    let artifact = directory.join("program");
    for (backend, mut command) in [
        ("bni", {
            let mut command = bni();
            command.arg("check").arg(&entry);
            command
        }),
        ("bnc", {
            let mut command = bnc();
            command.arg(&entry).arg("-o").arg(&artifact);
            command
        }),
    ] {
        let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
            .unwrap_or_else(|error| panic!("run {backend}: {error}"));
        output.accept_expected_status();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.timed_out,
            "{backend} read the descriptor without a bound"
        );
        assert_eq!(output.status.code(), Some(1), "{backend}: {stderr}");
        assert!(stderr.contains("BINDING_INVALID"), "{backend}: {stderr}");
        assert!(stderr.contains("TestLib.binding"), "{backend}: {stderr}");
        assert!(stderr.contains(fragment), "{backend}: {stderr}");
    }
    assert!(!artifact.exists(), "bnc wrote no artifact");
}

#[test]
fn binding_carried_a_malformed_descriptor_stops_both_backends() {
    let directory = program_with_library("binding-malformed");
    fs::write(
        descriptor_path(&directory),
        "binding\t2\narchive\ttest_lib\nnative\tResponse.SetStatus\tsym\tthis\t-\tvoid\n",
    )
    .expect("plant a malformed descriptor");
    assert_refused_on_both_backends(&directory, "line 3");
}

#[test]
fn binding_carried_an_oversized_descriptor_stops_both_backends() {
    let directory = program_with_library("binding-oversized");
    let mut text = String::from("binding\t2\narchive\ttest_lib\n");
    while text.len() <= bn_ir::binding::MAX_BINDING_BYTES {
        text.push_str("# padding padding padding padding padding padding padding\n");
    }
    fs::write(descriptor_path(&directory), text).expect("plant an oversized descriptor");
    assert_refused_on_both_backends(&directory, &bn_ir::binding::MAX_BINDING_BYTES.to_string());
}

/// A descriptor that never ends (a link to `/dev/zero`) or never answers (a
/// FIFO with no writer) is refused before it is opened: it is not a regular
/// file. A bounded read alone would cover `/dev/zero` but not the FIFO, whose
/// open waits for a writer.
#[cfg(unix)]
#[test]
fn binding_carried_an_endless_descriptor_stops_both_backends() {
    let not_a_file = bn_catalog::text("modules", "binding.error.not_a_file");
    let directory = program_with_library("binding-endless");
    std::os::unix::fs::symlink("/dev/zero", descriptor_path(&directory))
        .expect("link the descriptor to an endless file");
    assert_refused_on_both_backends(&directory, not_a_file);

    let directory = program_with_library("binding-fifo");
    let status = std::process::Command::new("mkfifo")
        .arg(descriptor_path(&directory))
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
    assert_refused_on_both_backends(&directory, not_a_file);
}

#[test]
fn binding_carried_a_descriptor_that_is_a_directory_stops_both_backends() {
    let directory = program_with_library("binding-directory");
    fs::create_dir(descriptor_path(&directory)).expect("plant a directory");
    assert_refused_on_both_backends(&directory, "TestLib.binding");
}

/// A descriptor form the native emitter has no marshaling for (here an
/// `endpoint|error` result) is refused by `bnc` at the call, naming the
/// member, instead of being emitted as invalid LLVM.
fn build_unlowered_stub_archive(directory: &TestDir, entry: &Path) -> std::path::PathBuf {
    let module = lowered(entry);
    let table = module
        .library_bindings
        .values()
        .next()
        .expect("resolved TestLib binding");
    let hash_bytes = table
        .interface_hash
        .expect("resolved interface hash")
        .iter()
        .map(|b| format!("0x{b:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    let c_src = format!(
        "#include <stdint.h>\n\
         typedef struct {{ uint32_t abi_version; uint8_t interface_hash[32]; }} info_t;\n\
         const info_t bn_test_lib_library_info = {{ 0u, {{{hash_bytes}}} }};\n\
         void bn_rt_test_lib_response_destroy(void *p) {{ (void)p; }}\n\
         void *bn_test_lib_response_create(const void *c) {{ (void)c; return (void *)0; }}\n\
         int32_t bn_test_lib_response_set_status(const void *c, void *r, int32_t s, void *o) {{ (void)c; (void)r; (void)s; (void)o; return 0; }}\n\
         int32_t bn_test_lib_response_status(const void *c, void *r) {{ (void)c; (void)r; return 200; }}\n"
    );
    let c_path = directory.join("test_lib.c");
    let o_path = directory.join("test_lib.o");
    let lib_dir = directory.join("libs");
    fs::create_dir_all(&lib_dir).expect("create libs");
    let archive_name = if cfg!(windows) {
        "test_lib.lib"
    } else {
        "libtest_lib.a"
    };
    let archive_path = lib_dir.join(archive_name);
    fs::write(&c_path, c_src).expect("write test_lib.c");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let cc_out = std::process::Command::new(&cc_bin)
        .args(["-c"])
        .arg(&c_path)
        .arg("-o")
        .arg(&o_path)
        .output()
        .expect("compile stub");
    assert!(
        cc_out.status.success(),
        "compile stub: {}",
        String::from_utf8_lossy(&cc_out.stderr)
    );
    let ar_out = std::process::Command::new("llvm-ar")
        .arg("crs")
        .arg(&archive_path)
        .arg(&o_path)
        .output()
        .expect("archive stub");
    assert!(
        ar_out.status.success(),
        "archive stub: {}",
        String::from_utf8_lossy(&ar_out.stderr)
    );
    lib_dir
}

#[test]
fn binding_carried_a_form_without_lowering_is_refused_at_its_call_on_bnc() {
    let endpoint_module = "\
IMPORT HOST.NativeHandle AS NativeHandle
IMPORT HOST.Net AS Net
EXPORT CLASS Response EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Status() AS INTEGER
    END FUNCTION
    PUBLIC FUNCTION SetStatus(status AS INTEGER) AS Net.Endpoint OR Error
    END FUNCTION
END CLASS
";
    let endpoint_program = "\
IMPORT HOST.Net AS Net
IMPORT TestLib AS Web

FUNCTION Start() AS VOID
    LET response AS Web.Response = NEW Web.Response()
    LET set AS Net.Endpoint OR Error = response.SetStatus(201)
    IF set IS Error THEN
        STOP 1
    END IF
    PRINT response.Status()
END FUNCTION
";
    let directory = program_with_library_module("binding-unlowered", endpoint_module);
    fs::write(directory.join("main.bn"), endpoint_program).expect("write endpoint main.bn");
    let planted = "binding\t2\nabi\t0\narchive\ttest_lib\ndestroy\tResponse\tbn_rt_test_lib_response_destroy\nsymbol\tResponse.CONSTRUCTOR\tbn_test_lib_response_create\nsymbol\tResponse.SetStatus\tbn_test_lib_response_set_status\n";
    fs::write(descriptor_path(&directory), planted).expect("plant a descriptor");
    let entry = directory.join("main.bn");
    let lib_dir = build_unlowered_stub_archive(&directory, &entry);

    let artifact = directory.join("program");
    let mut command = bnc();
    command
        .arg("--library-path")
        .arg(&lib_dir)
        .arg(&entry)
        .arg("-o")
        .arg(&artifact);
    let mut output = run(command.current_dir(directory.path()), None, TOOL_TIMEOUT)
        .unwrap_or_else(|error| panic!("run bnc: {error}"));
    output.accept_expected_status();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("TARGET_UNSUPPORTED_OP"), "{stderr}");
    assert!(
        stderr.contains("TestLib calls: Response.SetStatus"),
        "{stderr}"
    );
    assert!(stderr.contains("main.bn:6:"), "{stderr}");
}
