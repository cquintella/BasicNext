// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bni` calls a shared object by a list of call shapes. A member outside the
//! list is refused before `Start`, and the message says that `bni` has no call
//! for it, not that the library disagrees with its descriptor: a compiled
//! program calls the same member of the same library.

use std::fs;
use std::process::Command;

use bn_ir::binding::{
    AbiType, BINDING_FORMAT_VERSION, BindingTable, MemberBinding, NativeBinding, Receiver,
    ResultConvention,
};

use super::abi_c_library::{
    TOOL_TIMEOUT, assert_generated_header, compile_shared_provider, dyn_shared_lib_name,
    dyn_target_dir, header_path, set_owner_only_write_mode,
};
use super::support::{TestDir, bnc, bni, run};

const MODULE: &str = "\
EXPORT FUNCTION Mix(scale AS FLOAT, text AS STRING, offset AS FLOAT, count AS INTEGER) AS FLOAT
END FUNCTION
";
const BINDING: &str = "binding\t2\nabi\t0\narchive\tbn_odd_shape\n";
const PROGRAM: &str = "\
IMPORT BNOddShape AS Odd

FUNCTION Start() AS VOID
    PRINT Odd.Mix(1.5, \"unused\", 0.25, 2)
END FUNCTION
";

fn table() -> BindingTable {
    let mut table = BindingTable {
        version: BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_odd_shape".to_owned(),
        ..BindingTable::default()
    };
    table.members.insert(
        "Mix".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_odd_shape_mix".to_owned(),
            parameters: vec![
                AbiType::Float64,
                AbiType::String,
                AbiType::Float64,
                AbiType::Int32,
            ],
            result: ResultConvention::Value(AbiType::Float64),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    table
}

fn library_source(hash: &[u8; 32]) -> String {
    let hash: Vec<String> = hash.iter().map(|byte| format!("0x{byte:02x}u")).collect();
    let hash = hash.join(", ");
    format!(
        "#include \"bn_abi.h\"\n\
         #if defined(_WIN32)\n\
         #define BN_EXPORT __declspec(dllexport)\n\
         #else\n\
         #define BN_EXPORT __attribute__((visibility(\"default\")))\n\
         #endif\n\
         BN_EXPORT double bn_odd_shape_mix(const bn_ctx *ctx, double scale, uint64_t text, double offset, int32_t count) {{\n\
             (void)ctx; (void)text;\n\
             return scale * count + offset;\n\
         }}\n\
         BN_EXPORT const bn_library_info bn_odd_shape_library_info = {{ 0u, {{{hash}}} }};\n"
    )
}

#[test]
fn an_unsupported_call_shape_names_the_missing_call_of_bni() {
    let header = header_path();
    assert_generated_header(&header);
    let directory = TestDir::new("odd-shape").expect("create test directory");
    let root = directory.path();
    set_owner_only_write_mode(root);
    let modules = root.join("modules/bn");
    fs::create_dir_all(&modules).expect("create modules/bn");
    fs::write(modules.join("BNOddShape.bn"), MODULE).expect("write module");
    fs::write(modules.join("BNOddShape.binding"), BINDING).expect("write binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM).expect("write main.bn");

    let providers = root.join("providers");
    let arch = providers.join(dyn_target_dir());
    fs::create_dir_all(&arch).expect("create provider directory");
    set_owner_only_write_mode(&providers);
    set_owner_only_write_mode(&arch);
    compile_shared_provider(
        &header,
        &root.join("odd_shape.c"),
        &library_source(&bn_ir::binding::compute_interface_hash(&table(), &[])),
        &arch.join(dyn_shared_lib_name("bn_odd_shape")),
    );
    let config = root.join("bnconfig.toml");
    fs::write(
        &config,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write bnconfig.toml");

    let interpreted = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni");
    let stderr = String::from_utf8_lossy(&interpreted.stderr);
    assert_eq!(interpreted.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(
            "`bni` has no call for the shape of `bn_odd_shape_mix`, \
             (f64, string, f64, i32) -> f64; `bnc` compiles it"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("does not match"), "{stderr}");

    let artifact = root.join(format!("odd{}", std::env::consts::EXE_SUFFIX));
    let built = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .arg("--dynamic-libraries")
            .arg(&main_bn)
            .arg("-o")
            .arg(&artifact),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let native = run(
        Command::new(&artifact)
            .current_dir(root)
            .env("BN_HOST_CONFIG", &config)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run the executable");
    assert_eq!(
        (
            native.status.code(),
            String::from_utf8_lossy(&native.stdout).as_ref()
        ),
        (Some(0), "3.25\n"),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
}
