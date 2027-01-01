// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that LLVM lowering and `bnc` linking select native providers
//! solely from the declared `<Module>.binding` archive and symbol names,
//! independent of `bn_*` symbol prefixes, and diagnose missing static or
//! dynamic providers cleanly without a `bnstd` checkout.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use bn_ir::binding::{
    AbiType, BINDING_FORMAT_VERSION, BindingTable, HandleBinding, MemberBinding, NativeBinding,
    Receiver, ResultConvention, compute_interface_hash,
};
use support::native_provider::{
    assert_generated_header, compile_shared_provider, compile_static_provider,
    format_hash_initializer, header_path, set_owner_only_write_mode, shared_lib_name,
    static_lib_name, target_dir,
};
use support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const MODULE_SOURCE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS Counter EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(initial AS INTEGER)
    END FUNCTION
    PUBLIC FUNCTION Bump(delta AS INTEGER) AS INTEGER
    END FUNCTION
    PUBLIC STATIC FUNCTION SumPair(a AS INTEGER, b AS INTEGER) AS INTEGER
    END FUNCTION
    PUBLIC STATIC FUNCTION Divide(a AS INTEGER, b AS INTEGER) AS INTEGER OR Error
    END FUNCTION
END CLASS
";

const BINDING_SOURCE: &str = "\
binding\t2
abi\t0
archive\tvendor_calc_xyz
destroy\tCounter\tvendor_xyz_counter_drop
symbol\tCounter.CONSTRUCTOR\tvendor_xyz_counter_new
symbol\tCounter.Bump\tvendor_xyz_counter_bump
symbol\tCounter.SumPair\tvendor_xyz_sum_pair
symbol\tCounter.Divide\tvendor_xyz_divide
";

const MISSING_BINDING_SOURCE: &str = "\
binding\t2
abi\t0
archive\tmissing_vendor_xyz
destroy\tCounter\tvendor_xyz_counter_drop
symbol\tCounter.CONSTRUCTOR\tvendor_xyz_counter_new
symbol\tCounter.Bump\tvendor_xyz_counter_bump
symbol\tCounter.SumPair\tvendor_xyz_sum_pair
symbol\tCounter.Divide\tvendor_xyz_divide
";

const PROGRAM_SOURCE: &str = "\
IMPORT VendorCalc AS Calc

FUNCTION Start() AS VOID
    LET sum AS INTEGER = Calc.Counter.SumPair(19, 23)
    LET c AS Calc.Counter = NEW Calc.Counter(10)
    LET bumped AS INTEGER = c.Bump(7)
    LET ok AS INTEGER OR Error = Calc.Counter.Divide(84, 2)
    LET bad AS INTEGER OR Error = Calc.Counter.Divide(10, 0)
    IF ok IS Error THEN
        STOP 1
    END IF
    IF bad IS Error THEN
        PRINT sum, bumped, ok, bad.Code, bad.Operation
    ELSE
        STOP 2
    END IF
    RELEASE c
END FUNCTION
";

const EXPECTED_OUTPUT: &str = "42 17 42 17 VendorCalc.Counter.Divide\n";

fn vendor_table() -> BindingTable {
    let mut table = BindingTable {
        version: BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "vendor_calc_xyz".to_owned(),
        ..BindingTable::default()
    };
    table.handles.insert(
        "Counter".to_owned(),
        HandleBinding::Arc {
            destructor: "vendor_xyz_counter_drop".to_owned(),
        },
    );
    table.members.insert(
        "Counter.CONSTRUCTOR".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "vendor_xyz_counter_new".to_owned(),
            parameters: vec![AbiType::Int32],
            result: ResultConvention::Value(AbiType::Handle),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    table.members.insert(
        "Counter.Bump".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "vendor_xyz_counter_bump".to_owned(),
            parameters: vec![AbiType::Int32],
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Instance,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        }),
    );
    table.members.insert(
        "Counter.SumPair".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "vendor_xyz_sum_pair".to_owned(),
            parameters: vec![AbiType::Int32, AbiType::Int32],
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        }),
    );
    table.members.insert(
        "Counter.Divide".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "vendor_xyz_divide".to_owned(),
            parameters: vec![AbiType::Int32, AbiType::Int32],
            result: ResultConvention::ValueOrError(AbiType::Int64),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        }),
    );
    table
}

fn provider_c_source(hash: &[u8; 32]) -> String {
    let hash_init = format_hash_initializer(hash);
    format!(
        r#"#include <stdint.h>
#include <stdlib.h>
#include "bn_abi.h"

#ifdef _WIN32
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif

static char OP_DIVIDE[] = "VendorCalc.Counter.Divide";
static char MSG_DIV_ZERO[] = "division by zero";
static char CAUSE_DIV_ZERO[] = "denominator was 0";

typedef struct vendor_counter {{
    int32_t value;
}} vendor_counter;

BN_EXPORT void vendor_xyz_counter_drop(void *payload) {{
    if (payload != NULL) {{
        free(payload);
    }}
}}

BN_EXPORT uint64_t vendor_xyz_counter_new(const bn_ctx *ctx, int32_t initial) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_register == NULL) {{
        return 0;
    }}
    vendor_counter *box = (vendor_counter *)malloc(sizeof(vendor_counter));
    if (box == NULL) {{
        return 0;
    }}
    box->value = initial;
    uint64_t id = ctx->host->arc_register(
        ctx->host_context,
        "VendorCalc.Counter",
        box,
        vendor_xyz_counter_drop
    );
    if (id == 0) {{
        free(box);
    }}
    return id;
}}

BN_EXPORT int32_t vendor_xyz_counter_bump(const bn_ctx *ctx, uint64_t handle, int32_t delta) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {{
        return -1;
    }}
    vendor_counter *box = (vendor_counter *)ctx->host->arc_resolve(
        ctx->host_context,
        handle,
        "VendorCalc.Counter"
    );
    if (box == NULL) {{
        return -1;
    }}
    box->value += delta;
    return box->value;
}}

BN_EXPORT int32_t vendor_xyz_sum_pair(const bn_ctx *ctx, int32_t a, int32_t b) {{
    (void)ctx;
    return a + b;
}}

BN_EXPORT int32_t vendor_xyz_divide(const bn_ctx *ctx, int32_t a, int32_t b, int64_t *out) {{
    if (b == 0) {{
        if (out != NULL) {{
            *out = 0;
        }}
        if (ctx != NULL && ctx->report != NULL) {{
            ctx->report->operation = OP_DIVIDE;
            ctx->report->message = MSG_DIV_ZERO;
            ctx->report->cause = CAUSE_DIV_ZERO;
            ctx->report->code = 17;
        }}
        return 17;
    }}
    if (out != NULL) {{
        *out = (int64_t)(a / b);
    }}
    return 0;
}}

BN_EXPORT const bn_library_info bn_vendor_calc_xyz_library_info = {{ 0u, {{{hash_init}}} }};
"#
    )
}

#[track_caller]
fn verify_emitted_llvm_declarations(root: &Path, static_lib_dir: &Path, main_bn: &Path) {
    let ll_static = root.join("emitted_static.ll");
    let out_static = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--emit")
            .arg("llvm")
            .arg("--library-path")
            .arg(static_lib_dir)
            .arg(main_bn)
            .arg("-o")
            .arg(&ll_static),
        None,
        TOOL_TIMEOUT,
    )
    .expect("emit static llvm");
    assert!(
        out_static.status.success(),
        "bnc --emit llvm (static) failed: {}",
        String::from_utf8_lossy(&out_static.stderr)
    );
    let llvm_ir = fs::read_to_string(&ll_static).expect("read emitted static LLVM IR");
    for symbol in [
        "@vendor_xyz_counter_new",
        "@vendor_xyz_counter_bump",
        "@vendor_xyz_sum_pair",
        "@vendor_xyz_divide",
    ] {
        assert!(
            llvm_ir.contains(symbol),
            "emitted static LLVM IR missing custom-prefixed symbol {symbol}"
        );
    }

    let ll_dyn = root.join("emitted_dynamic.ll");
    let out_dyn = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--emit")
            .arg("llvm")
            .arg("--dynamic-libraries")
            .arg(main_bn)
            .arg("-o")
            .arg(&ll_dyn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("emit dynamic llvm");
    assert!(
        out_dyn.status.success(),
        "bnc --emit llvm (dynamic) failed: {}",
        String::from_utf8_lossy(&out_dyn.stderr)
    );
    let dyn_ir = fs::read_to_string(&ll_dyn).expect("read emitted dynamic LLVM IR");
    assert!(
        dyn_ir.contains("vendor_calc_xyz"),
        "dynamic LLVM IR must bind provider `vendor_calc_xyz`"
    );
    for symbol in [
        "vendor_xyz_counter_drop",
        "vendor_xyz_counter_new",
        "vendor_xyz_counter_bump",
        "vendor_xyz_sum_pair",
        "vendor_xyz_divide",
    ] {
        assert!(
            dyn_ir.contains(symbol),
            "emitted dynamic LLVM IR missing custom-prefixed symbol {symbol}"
        );
    }
}

#[track_caller]
fn run_static_bnc(root: &Path, static_lib_dir: &Path, main_bn: &Path) -> String {
    let binary = root.join(format!("app_static{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--library-path")
            .arg(static_lib_dir)
            .arg(main_bn)
            .arg("-o")
            .arg(&binary),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile static bnc");
    assert!(
        compiled.status.success(),
        "static bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let out = run(
        Command::new(&binary).current_dir(root).env("BN_HOME", root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run static bnc binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "static bnc binary failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "static bnc unexpected stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[track_caller]
fn run_dynamic_bnc(root: &Path, config_path: &Path, main_bn: &Path) -> String {
    let binary = root.join(format!("app_dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--dynamic-libraries")
            .arg(main_bn)
            .arg("-o")
            .arg(&binary),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile dynamic bnc");
    assert!(
        compiled.status.success(),
        "dynamic bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let out = run(
        Command::new(&binary)
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", config_path)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run dynamic bnc binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "dynamic bnc binary failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "dynamic bnc unexpected stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[track_caller]
fn run_bni_reference(root: &Path, config_path: &Path, main_bn: &Path) -> String {
    let out = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", config_path)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni");
    assert_eq!(
        out.status.code(),
        Some(0),
        "bni failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "bni unexpected stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn static_and_dynamic_builds_select_declared_provider_independently_of_symbol_prefix() {
    let header = header_path();
    assert_generated_header(&header);

    let dir = TestDir::new("core-link-isolated").expect("create core-link-isolated dir");
    let root = dir.path();
    set_owner_only_write_mode(root);

    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("VendorCalc.bn"), MODULE_SOURCE).expect("write VendorCalc.bn");
    fs::write(modules_dir.join("VendorCalc.binding"), BINDING_SOURCE)
        .expect("write VendorCalc.binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM_SOURCE).expect("write main.bn");

    let hash = compute_interface_hash(&vendor_table(), &[]);
    let c_source = provider_c_source(&hash);

    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);
    let shlib = arch_dir.join(shared_lib_name("vendor_calc_xyz"));
    compile_shared_provider(&header, &root.join("vendor_dyn.c"), &c_source, &shlib);

    let static_lib_dir = root.join("static_lib");
    fs::create_dir_all(&static_lib_dir).expect("create static_lib dir");
    let archive = static_lib_dir.join(static_lib_name("vendor_calc_xyz"));
    compile_static_provider(
        &header,
        &root.join("vendor_static.c"),
        &c_source,
        &static_lib_dir,
        &archive,
    );

    let config_path = root.join("bnconfig.toml");
    fs::write(
        &config_path,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write bnconfig.toml");

    verify_emitted_llvm_declarations(root, &static_lib_dir, &main_bn);

    let bni_stdout = run_bni_reference(root, &config_path, &main_bn);
    let static_stdout = run_static_bnc(root, &static_lib_dir, &main_bn);
    let dynamic_stdout = run_dynamic_bnc(root, &config_path, &main_bn);

    assert_eq!(bni_stdout, EXPECTED_OUTPUT, "bni stdout mismatch");
    assert_eq!(static_stdout, EXPECTED_OUTPUT, "static bnc stdout mismatch");
    assert_eq!(
        dynamic_stdout, EXPECTED_OUTPUT,
        "dynamic bnc stdout mismatch"
    );
}

#[test]
fn missing_provider_is_diagnosed_cleanly_without_bnstd_checkout() {
    let dir = TestDir::new("core-link-missing").expect("create core-link-missing dir");
    let root = dir.path();
    set_owner_only_write_mode(root);

    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("VendorCalc.bn"), MODULE_SOURCE).expect("write VendorCalc.bn");
    fs::write(
        modules_dir.join("VendorCalc.binding"),
        MISSING_BINDING_SOURCE,
    )
    .expect("write missing VendorCalc.binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM_SOURCE).expect("write main.bn");

    let empty_lib_dir = root.join("empty_static_lib");
    fs::create_dir_all(&empty_lib_dir).expect("create empty static lib dir");
    let missing_bin = root.join(format!(
        "app_missing_static{}",
        std::env::consts::EXE_SUFFIX
    ));

    let static_out = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--library-path")
            .arg(&empty_lib_dir)
            .arg(&main_bn)
            .arg("-o")
            .arg(&missing_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc with missing static archive");
    assert!(
        !static_out.status.success(),
        "bnc must refuse a missing static provider"
    );
    assert!(
        !missing_bin.exists(),
        "bnc must not emit an executable when a static provider is missing"
    );
    let static_stderr = String::from_utf8_lossy(&static_out.stderr);
    assert!(
        static_stderr.contains("missing_vendor_xyz"),
        "static missing-provider diagnostic should name missing_vendor_xyz: {static_stderr}"
    );

    let dyn_bin = root.join(format!(
        "app_missing_dynamic{}",
        std::env::consts::EXE_SUFFIX
    ));
    let dyn_compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--dynamic-libraries")
            .arg(&main_bn)
            .arg("-o")
            .arg(&dyn_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile dynamic bnc with missing provider");
    assert!(
        dyn_compiled.status.success(),
        "bnc --dynamic-libraries should compile cleanly without a bnstd checkout: {}",
        String::from_utf8_lossy(&dyn_compiled.stderr)
    );

    let empty_providers = root.join("empty_providers");
    fs::create_dir_all(&empty_providers).expect("create empty providers dir");
    set_owner_only_write_mode(&empty_providers);
    let config_path = root.join("bnconfig.toml");
    fs::write(
        &config_path,
        "[host.libraries]\nnative_roots = [\"empty_providers\"]\n",
    )
    .expect("write empty bnconfig.toml");

    let dyn_run = run(
        Command::new(&dyn_bin)
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &config_path)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run dynamic binary with missing shared provider");
    assert!(
        dyn_run.status.code().is_some_and(|code| code != 0),
        "dynamic binary with missing provider must exit cleanly with non-zero status, got {:?}",
        dyn_run.status
    );
    let dyn_stderr = String::from_utf8_lossy(&dyn_run.stderr);
    assert!(
        dyn_stderr.contains("LIBRARY_LOAD_REFUSED") && dyn_stderr.contains("missing_vendor_xyz"),
        "dynamic missing-provider stderr must report LIBRARY_LOAD_REFUSED and missing_vendor_xyz: {dyn_stderr}"
    );
}

fn compile_swap_probe(root: &Path, probe_bin: &Path) {
    let probe_c = root.join("clang_swap_probe.c");
    fs::write(
        &probe_c,
        r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int ends_with(const char *text, const char *suffix) {
    size_t text_len = strlen(text);
    size_t suffix_len = strlen(suffix);
    if (suffix_len > text_len) {
        return 0;
    }
    return strcmp(text + text_len - suffix_len, suffix) == 0;
}

int main(int argc, char **argv) {
    const char *source_archive = getenv("BN_TEST_SOURCE_ARCHIVE");
    const char *archive_suffix = getenv("BN_TEST_ARCHIVE_SUFFIX");
    const char *probe_out = getenv("BN_TEST_PROBE_OUT");
    if (source_archive == NULL || archive_suffix == NULL || probe_out == NULL) {
        fprintf(stderr, "missing probe env\n");
        return 10;
    }
    /* Simulate a local attacker swapping the source archive between bnc pre-check and clang. */
    FILE *victim = fopen(source_archive, "wb");
    if (victim == NULL) {
        fprintf(stderr, "cannot overwrite source archive\n");
        return 11;
    }
    fwrite("TAMPERED", 1, 8, victim);
    fclose(victim);

    const char *linked_arg = NULL;
    for (int i = 1; i < argc; i++) {
        if (ends_with(argv[i], archive_suffix)) {
            linked_arg = argv[i];
            break;
        }
    }
    if (linked_arg == NULL) {
        fprintf(stderr, "archive argument not passed to clang\n");
        return 12;
    }
    if (strcmp(linked_arg, source_archive) == 0) {
        fprintf(stderr, "clang received un-staged source path directly: %s\n", linked_arg);
        return 13;
    }
    FILE *linked = fopen(linked_arg, "rb");
    if (linked == NULL) {
        fprintf(stderr, "cannot open linked archive: %s\n", linked_arg);
        return 14;
    }
    char magic[8];
    size_t read_len = fread(magic, 1, sizeof(magic), linked);
    fclose(linked);
    if (read_len != 8 || memcmp(magic, "!<arch>\n", 8) != 0) {
        fprintf(stderr, "linked archive was tampered or invalid\n");
        return 15;
    }
    FILE *out = fopen(probe_out, "wb");
    if (out != NULL) {
        fputs(linked_arg, out);
        fclose(out);
    }
    return 0;
}
"#,
    )
    .expect("write clang_swap_probe.c");

    let compiled = run(
        Command::new("clang").arg(&probe_c).arg("-o").arg(probe_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile clang_swap_probe");
    assert!(
        compiled.status.success(),
        "failed to compile swap probe: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

#[track_caller]
fn assert_staged_build_links_private_copies(
    root: &Path,
    static_lib_dir: &Path,
    archive_name: &str,
    main_bn: &Path,
) {
    let binary = root.join(format!("app_staged{}", std::env::consts::EXE_SUFFIX));
    let build_log = root.join("staged.bnbuild.log");
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--library-path")
            .arg(static_lib_dir)
            .arg("--log-level")
            .arg("debug")
            .arg("--log-file")
            .arg(&build_log)
            .arg(main_bn)
            .arg("-o")
            .arg(&binary),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile staged bnc");
    assert!(
        compiled.status.success(),
        "staged bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run_out = run(
        Command::new(&binary).current_dir(root).env("BN_HOME", root),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run staged binary");
    assert_eq!(
        run_out.status.code(),
        Some(0),
        "staged binary failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout),
        EXPECTED_OUTPUT,
        "staged binary stdout mismatch"
    );

    let log_text = fs::read_to_string(&build_log).expect("read staged build log");
    let invoke_line = log_text
        .lines()
        .find(|line| line.contains("phase=external event=invoke"))
        .expect("debug build log must contain clang invoke line");
    assert!(
        !invoke_line.contains("static_lib"),
        "clang must link a staged archive, not the source directory directly:\n{invoke_line}"
    );
    assert!(
        invoke_line.contains(".main.bnbuild-") && invoke_line.contains(archive_name),
        "clang argv must reference the staged archive inside the private build directory:\n{invoke_line}"
    );
    let remaining_build_dirs: Vec<_> = fs::read_dir(root)
        .expect("read root dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".main.bnbuild-")
        })
        .collect();
    assert!(
        remaining_build_dirs.is_empty(),
        "private build directory must be cleaned up on exit: {remaining_build_dirs:?}"
    );
}

#[track_caller]
fn assert_live_swap_isolated_and_tampered_refused(
    root: &Path,
    static_lib_dir: &Path,
    archive: &Path,
    archive_name: &str,
    main_bn: &Path,
) {
    let probe_dir = root.join("probe_run");
    fs::create_dir_all(&probe_dir).expect("create probe_run dir");
    let wrapper_exe = probe_dir.join(format!("swap_probe{}", std::env::consts::EXE_SUFFIX));
    compile_swap_probe(&probe_dir, &wrapper_exe);
    let probe_out = probe_dir.join("staged_path.txt");
    let wrapper_toml = wrapper_exe.to_string_lossy().replace('\\', "/");
    fs::write(
        probe_dir.join("bnconfig.toml"),
        format!("[toolchain]\nclang = \"{wrapper_toml}\"\n"),
    )
    .expect("write bnconfig.toml for swap probe");

    let target_exe = probe_dir.join(format!("unused_out{}", std::env::consts::EXE_SUFFIX));
    let probe_build = run(
        bnc()
            .current_dir(&probe_dir)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .env("BN_TEST_SOURCE_ARCHIVE", archive)
            .env("BN_TEST_ARCHIVE_SUFFIX", archive_name)
            .env("BN_TEST_PROBE_OUT", &probe_out)
            .args(["--config", "bnconfig.toml"])
            .arg("--library-path")
            .arg(static_lib_dir)
            .arg(main_bn)
            .arg("-o")
            .arg(&target_exe),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc with swap probe");
    assert!(
        probe_build.status.success(),
        "swap probe failed (TOCTOU vulnerability): {}",
        String::from_utf8_lossy(&probe_build.stderr)
    );
    let staged_seen = fs::read_to_string(&probe_out).expect("read staged path from swap probe");
    assert!(
        staged_seen.contains(".main.bnbuild-"),
        "probe must observe a staged archive inside .main.bnbuild-*: {staged_seen}"
    );
    assert!(
        !Path::new(&staged_seen).exists(),
        "staged archive must be removed after bnc exits: {staged_seen}"
    );

    let tampered_bin = root.join(format!("app_tampered{}", std::env::consts::EXE_SUFFIX));
    let mut tampered = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .env_remove("BN_LIBRARY_PATH")
            .arg("--library-path")
            .arg(static_lib_dir)
            .arg(main_bn)
            .arg("-o")
            .arg(&tampered_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc on tampered archive");
    tampered.accept_expected_status();
    assert_eq!(
        tampered.status.code(),
        Some(1),
        "bnc must reject tampered archive with exit 1"
    );
    let tampered_err = String::from_utf8_lossy(&tampered.stderr);
    assert!(
        tampered_err.contains("BINDING_INVALID"),
        "tampered archive must fail with BINDING_INVALID:\n{tampered_err}"
    );
    assert!(
        !tampered_bin.exists(),
        "bnc must not emit an executable for a tampered archive"
    );
}

#[track_caller]
fn assert_empty_cargo_target_dir_ignored(root: &Path) {
    let cwd_trap = root.join("empty_target_cwd");
    let cwd_debug = cwd_trap.join("debug");
    fs::create_dir_all(&cwd_debug).expect("create cwd/debug");
    fs::write(
        cwd_debug.join(static_lib_name("missing_vendor_xyz")),
        b"TAMPERED",
    )
    .expect("plant archive in cwd/debug");
    let missing_modules = cwd_trap.join("modules/bn");
    fs::create_dir_all(&missing_modules).expect("create missing modules/bn");
    fs::write(missing_modules.join("VendorCalc.bn"), MODULE_SOURCE).expect("write VendorCalc.bn");
    fs::write(
        missing_modules.join("VendorCalc.binding"),
        MISSING_BINDING_SOURCE,
    )
    .expect("write missing binding");
    let missing_main = cwd_trap.join("main.bn");
    fs::write(&missing_main, PROGRAM_SOURCE).expect("write missing main.bn");
    let mut empty_target_check = run(
        bni()
            .current_dir(&cwd_trap)
            .env("BN_HOME", &cwd_trap)
            .env("CARGO_TARGET_DIR", "")
            .env_remove("BN_LIBRARY_PATH")
            .arg("check")
            .arg(&missing_main),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni check with empty CARGO_TARGET_DIR");
    empty_target_check.accept_expected_status();
    assert!(
        empty_target_check.status.success(),
        "empty CARGO_TARGET_DIR must not pick up relative ./debug archive:\n{}",
        String::from_utf8_lossy(&empty_target_check.stderr)
    );
}

#[test]
fn archive_search_integrity() {
    let header = header_path();
    assert_generated_header(&header);

    let dir = TestDir::new("core-link-integrity").expect("create core-link-integrity dir");
    let root = dir.path();
    set_owner_only_write_mode(root);

    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("VendorCalc.bn"), MODULE_SOURCE).expect("write VendorCalc.bn");
    fs::write(modules_dir.join("VendorCalc.binding"), BINDING_SOURCE)
        .expect("write VendorCalc.binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM_SOURCE).expect("write main.bn");

    let hash = compute_interface_hash(&vendor_table(), &[]);
    let c_source = provider_c_source(&hash);
    let static_lib_dir = root.join("static_lib");
    fs::create_dir_all(&static_lib_dir).expect("create static_lib dir");
    let archive_name = static_lib_name("vendor_calc_xyz");
    let archive = static_lib_dir.join(&archive_name);
    compile_static_provider(
        &header,
        &root.join("vendor_static.c"),
        &c_source,
        &static_lib_dir,
        &archive,
    );

    assert_staged_build_links_private_copies(root, &static_lib_dir, &archive_name, &main_bn);
    assert_live_swap_isolated_and_tampered_refused(
        root,
        &static_lib_dir,
        &archive,
        &archive_name,
        &main_bn,
    );
    assert_empty_cargo_target_dir_ignored(root);
}
