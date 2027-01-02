// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! End-to-end 3-mode parity (`bni`, static `bnc`, `bnc --dynamic-libraries`)
//! for ABI 0 signatures including floats, empty non-`INT32` vectors, writable
//! `POINTER TO T[]` regions, tri-state `OR NA OR Error`, declared `stop`s, and
//! 6–8 flat argument dispatches, plus load-time `InterfaceHashMismatch` refusal.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bn_frontend::binding_resolve::resolve_binding_source;
use bn_ir::binding::{AbiType, BindingTable, MemberBinding};
use support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const PROBE_MODULE: &str = "\
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT FUNCTION FMA(a AS FLOAT, b AS FLOAT, c AS FLOAT) AS FLOAT
END FUNCTION
EXPORT FUNCTION Quantile(values AS FLOAT[], p AS FLOAT) AS FLOAT
END FUNCTION
EXPORT FUNCTION Dot(a AS FLOAT[], b AS FLOAT[]) AS FLOAT
END FUNCTION
EXPORT FUNCTION EmptyElemCode(values AS FLOAT[]) AS INT32
END FUNCTION
EXPORT FUNCTION FillInts(dest AS POINTER TO INTEGER[]) AS VOID OR Error
END FUNCTION
EXPORT FUNCTION FillFloats(dest AS POINTER TO FLOAT[]) AS VOID OR Error
END FUNCTION

EXPORT CLASS Table EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION GetCell(row AS INTEGER, col AS STRING) AS INT64 OR NA OR Error
    END FUNCTION
    PUBLIC FUNCTION FillNA(col AS STRING, fill AS FLOAT) AS VOID OR Error
    END FUNCTION
    PUBLIC FUNCTION Slice(r0 AS INTEGER, rc AS INTEGER, c0 AS INTEGER, cc AS INTEGER) AS Table OR Error
    END FUNCTION
    PUBLIC FUNCTION Select(rows AS INTEGER[], cols AS INTEGER[]) AS Table OR Error
    END FUNCTION
END CLASS
";

const PROBE_BINDING: &str = "\
binding\t2
abi\t0
archive\tbn_probe_abi0
stop\tDot\tVECTOR_LENGTH_MISMATCH
";

const MAIN_PROGRAM: &str = "\
IMPORT BNProbeAbi0 AS P

FUNCTION Start() AS VOID
    PRINT P.FMA(100000001.0, 99999999.0, -10000000000000000.0)
    LET qvals AS FLOAT[3] = [10.0, 20.0, 30.0]
    PRINT P.Quantile(qvals, 0.5)
    LET empty_f AS POINTER TO FLOAT[] = NEW FLOAT[0]
    LET d0 AS FLOAT[2] = [2.0, 3.0]
    LET d1 AS FLOAT[2] = [4.0, 5.0]
    PRINT P.Dot(d0, d1)
    PRINT P.EmptyElemCode(empty_f)
    RELEASE empty_f

    LET ints AS POINTER TO INTEGER[] = NEW INTEGER[4]
    LET floats AS POINTER TO FLOAT[] = NEW FLOAT[3]
    LET fi AS VOID OR Error = P.FillInts(ints)
    LET ff AS VOID OR Error = P.FillFloats(floats)
    IF fi IS Error OR ff IS Error THEN
        PRINT \"fill-error\"
    ELSE
        PRINT ints[0], ints[1], ints[2], ints[3]
        PRINT floats[0], floats[1], floats[2]
    END IF
    RELEASE ints
    RELEASE floats

    LET tbl AS P.Table = NEW P.Table()
    LET c_val AS INT64 OR NA OR Error = tbl.GetCell(2, \"x\")
    IF c_val IS INT64 THEN
        PRINT c_val
    END IF
    LET c_na AS INT64 OR NA OR Error = tbl.GetCell(0, \"x\")
    IF c_na IS NA THEN
        PRINT \"cell-na\"
    END IF
    LET c_err AS INT64 OR NA OR Error = tbl.GetCell(-1, \"x\")
    IF c_err IS Error THEN
        PRINT \"cell-err\", c_err.Code
    END IF

    LET ok_fill AS VOID OR Error = tbl.FillNA(\"x\", 2.5)
    LET bad_fill AS VOID OR Error = tbl.FillNA(\"x\", -1.0)
    IF ok_fill IS Error THEN
        PRINT \"fill-na-unexpected\"
    END IF
    IF bad_fill IS Error THEN
        PRINT \"fill-na-err\", bad_fill.Code
    END IF

    LET sliced AS P.Table OR Error = tbl.Slice(1, 2, 3, 4)
    IF sliced IS P.Table THEN
        LET sv AS INT64 OR NA OR Error = sliced.GetCell(1, \"x\")
        IF sv IS INT64 THEN
            PRINT sv
        END IF
        RELEASE sliced
    END IF

    LET rsel AS INTEGER[2] = [10, 20]
    LET csel AS INTEGER[3] = [1, 2, 3]
    LET picked AS P.Table OR Error = tbl.Select(rsel, csel)
    IF picked IS P.Table THEN
        LET pv AS INT64 OR NA OR Error = picked.GetCell(1, \"x\")
        IF pv IS INT64 THEN
            PRINT pv
        END IF
        RELEASE picked
    END IF

    RELEASE tbl
END FUNCTION
";

const EXPECTED_MAIN_STDOUT: &str = "\
-1.0
20.0
23.0
9
10 20 30 40
0.5 1.5 2.5
120
cell-na
cell-err 7
fill-na-err 8
1344
146
";

const DOT_STOP_PROGRAM: &str = "\
IMPORT BNProbeAbi0 AS P

FUNCTION Start() AS VOID
    LET a AS FLOAT[2] = [1.0, 2.0]
    LET b AS FLOAT[3] = [1.0, 2.0, 3.0]
    PRINT P.Dot(a, b)
END FUNCTION
";

fn header_path() -> PathBuf {
    workspace_root().join("target/debug/bn_abi.h")
}

fn dyn_target_dir() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn dyn_shared_lib_name(archive: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("lib{archive}.dylib")
    } else if cfg!(windows) {
        format!("{archive}.dll")
    } else {
        format!("lib{archive}.so")
    }
}

fn set_owner_only_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("set owner-only permissions");
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn format_hash_init(hash: &[u8; 32]) -> String {
    hash.iter()
        .map(|byte| format!("0x{byte:02x}u"))
        .collect::<Vec<_>>()
        .join(", ")
}

const PROBE_C_BODY: &str = r#"#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include "bn_abi.h"

#if defined(_WIN32)
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif

static int32_t report_err(const bn_ctx *ctx, int32_t code, const char *op, const char *msg) {
    if (ctx != NULL && ctx->report != NULL) {
        ctx->report->code = code;
        ctx->report->operation = (char *)op;
        ctx->report->message = (char *)msg;
        ctx->report->cause = (char *)"";
    }
    return code;
}

typedef struct {
    int64_t seed;
    double fill;
} probe_table;

BN_EXPORT void bn_probe_abi0_table_destroy(void *payload) {
    free(payload);
}

static uint64_t alloc_table(const bn_ctx *ctx, int64_t seed) {
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_register == NULL) {
        return 0;
    }
    probe_table *tbl = (probe_table *)malloc(sizeof(probe_table));
    if (tbl == NULL) {
        return 0;
    }
    tbl->seed = seed;
    tbl->fill = 0.0;
    uint64_t h = ctx->host->arc_register(
        ctx->host_context, "BNProbeAbi0.Table", tbl, bn_probe_abi0_table_destroy);
    if (h == 0) {
        free(tbl);
    }
    return h;
}

static probe_table *resolve_table(const bn_ctx *ctx, uint64_t handle) {
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {
        return NULL;
    }
    return (probe_table *)ctx->host->arc_resolve(
        ctx->host_context, handle, "BNProbeAbi0.Table");
}

BN_EXPORT double bn_probe_abi0_fma(const bn_ctx *ctx, double a, double b, double c) {
    (void)ctx;
    return fma(a, b, c);
}

BN_EXPORT double bn_probe_abi0_quantile(
    const bn_ctx *ctx, const uint8_t *ptr, int32_t len, int32_t elem, double p
) {
    (void)ctx;
    if (elem != 9 || len <= 0 || ptr == NULL) {
        return -1.0;
    }
    const double *vals = (const double *)ptr;
    int32_t idx = (int32_t)((double)(len - 1) * p);
    return vals[idx];
}

BN_EXPORT int32_t bn_probe_abi0_dot(
    const bn_ctx *ctx,
    const uint8_t *p1, int32_t l1, int32_t e1,
    const uint8_t *p2, int32_t l2, int32_t e2,
    double *out
) {
    if (l1 != l2 || e1 != 9 || e2 != 9) {
        return report_err(ctx, 3, "", "VECTOR_LENGTH_MISMATCH");
    }
    if (out == NULL) {
        return 1;
    }
    const double *a = (const double *)p1;
    const double *b = (const double *)p2;
    double acc = 0.0;
    for (int32_t i = 0; i < l1; i++) {
        acc += a[i] * b[i];
    }
    *out = acc;
    return 0;
}

BN_EXPORT int32_t bn_probe_abi0_empty_elem_code(
    const bn_ctx *ctx, const uint8_t *ptr, int32_t len, int32_t elem
) {
    (void)ctx;
    (void)ptr;
    if (len != 0) {
        return -99;
    }
    return elem;
}

BN_EXPORT int32_t bn_probe_abi0_fill_ints(
    const bn_ctx *ctx, uint8_t *ptr, int32_t len, int32_t elem
) {
    if (elem != 3 || len < 0 || (len > 0 && ptr == NULL)) {
        return report_err(ctx, 7, "FillInts", "bad int region");
    }
    int32_t *items = (int32_t *)ptr;
    for (int32_t i = 0; i < len; i++) {
        items[i] = (i + 1) * 10;
    }
    return 0;
}

BN_EXPORT int32_t bn_probe_abi0_fill_floats(
    const bn_ctx *ctx, uint8_t *ptr, int32_t len, int32_t elem
) {
    if (elem != 9 || len < 0 || (len > 0 && ptr == NULL)) {
        return report_err(ctx, 7, "FillFloats", "bad float region");
    }
    double *items = (double *)ptr;
    for (int32_t i = 0; i < len; i++) {
        items[i] = (double)i + 0.5;
    }
    return 0;
}

BN_EXPORT uint64_t bn_probe_abi0_table_new(const bn_ctx *ctx) {
    return alloc_table(ctx, 100);
}

BN_EXPORT int32_t bn_probe_abi0_table_get_cell(
    const bn_ctx *ctx, uint64_t handle, int32_t row, const char *col,
    int64_t *out, uint8_t *out_na
) {
    probe_table *tbl = resolve_table(ctx, handle);
    if (tbl == NULL || col == NULL || out == NULL || out_na == NULL || row < 0) {
        return report_err(ctx, 7, "Table.GetCell", "invalid cell");
    }
    if (row == 0) {
        *out_na = 1;
        return 0;
    }
    *out_na = 0;
    *out = tbl->seed + (int64_t)row * 10;
    return 0;
}

BN_EXPORT int32_t bn_probe_abi0_table_fill_na(
    const bn_ctx *ctx, uint64_t handle, const char *col, double fill
) {
    probe_table *tbl = resolve_table(ctx, handle);
    if (tbl == NULL || col == NULL || fill < 0.0) {
        return report_err(ctx, 8, "Table.FillNA", "negative fill");
    }
    tbl->fill = fill;
    return 0;
}

BN_EXPORT int32_t bn_probe_abi0_table_slice(
    const bn_ctx *ctx, uint64_t handle,
    int32_t r0, int32_t rc, int32_t c0, int32_t cc, uint64_t *out
) {
    probe_table *tbl = resolve_table(ctx, handle);
    if (tbl == NULL || out == NULL) {
        return report_err(ctx, 9, "Table.Slice", "bad slice");
    }
    int64_t seed = tbl->seed + (int64_t)r0 * 1000 + (int64_t)rc * 100
        + (int64_t)c0 * 10 + (int64_t)cc;
    uint64_t child = alloc_table(ctx, seed);
    if (child == 0) {
        return report_err(ctx, 9, "Table.Slice", "alloc failed");
    }
    *out = child;
    return 0;
}

BN_EXPORT int32_t bn_probe_abi0_table_select(
    const bn_ctx *ctx, uint64_t handle,
    const uint8_t *rp, int32_t rl, int32_t re,
    const uint8_t *cp, int32_t cl, int32_t ce,
    uint64_t *out
) {
    probe_table *tbl = resolve_table(ctx, handle);
    if (tbl == NULL || out == NULL || re != 3 || ce != 3) {
        return report_err(ctx, 10, "Table.Select", "bad select");
    }
    const int32_t *rows = (const int32_t *)rp;
    const int32_t *cols = (const int32_t *)cp;
    int64_t total = tbl->seed;
    for (int32_t i = 0; i < rl; i++) {
        total += rows[i];
    }
    for (int32_t i = 0; i < cl; i++) {
        total += cols[i];
    }
    uint64_t child = alloc_table(ctx, total);
    if (child == 0) {
        return report_err(ctx, 10, "Table.Select", "alloc failed");
    }
    *out = child;
    return 0;
}
"#;

fn probe_c_source(hash: &[u8; 32]) -> String {
    let hash_init = format_hash_init(hash);
    format!(
        "{PROBE_C_BODY}\nBN_EXPORT const bn_library_info bn_probe_abi0_library_info = {{ 0u, {{{hash_init}}} }};\n"
    )
}

fn compile_static_and_shared(header: &Path, c_path: &Path, static_dir: &Path, shlib_path: &Path) {
    let cc = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("header parent");
    let obj_path = static_dir.join("bn_probe_abi0.o");
    let compile_obj = Command::new(&cc)
        .args(["-Wall", "-Werror", "-c"])
        .arg("-I")
        .arg(include)
        .arg(c_path)
        .arg("-o")
        .arg(&obj_path)
        .output()
        .expect("compile C object");
    assert!(
        compile_obj.status.success(),
        "C object compile failed: {}",
        String::from_utf8_lossy(&compile_obj.stderr)
    );

    let archive_name = if cfg!(windows) {
        "bn_probe_abi0.lib"
    } else {
        "libbn_probe_abi0.a"
    };
    let ar_out = Command::new("llvm-ar")
        .arg("crs")
        .arg(static_dir.join(archive_name))
        .arg(&obj_path)
        .output()
        .expect("run llvm-ar");
    assert!(
        ar_out.status.success(),
        "llvm-ar failed: {}",
        String::from_utf8_lossy(&ar_out.stderr)
    );

    let mut sh_cmd = Command::new(&cc);
    sh_cmd.args(["-Wall", "-Werror", "-shared"]);
    if !cfg!(windows) {
        sh_cmd.arg("-fPIC");
    }
    let sh_out = sh_cmd
        .arg("-I")
        .arg(include)
        .arg(c_path)
        .arg("-o")
        .arg(shlib_path)
        .output()
        .expect("compile shared library");
    assert!(
        sh_out.status.success(),
        "shared library compile failed: {}",
        String::from_utf8_lossy(&sh_out.stderr)
    );
    set_owner_only_mode(shlib_path);
}

fn resolved_probe_table() -> BindingTable {
    let raw = BindingTable::parse(PROBE_BINDING).expect("parse binding");
    let table = resolve_binding_source(PROBE_MODULE, raw).expect("resolve probe binding");
    let Some(MemberBinding::Native(fill_ints)) = table.member("FillInts") else {
        panic!("FillInts must be native");
    };
    assert_eq!(
        fill_ints.parameters,
        vec![AbiType::Region],
        "FillInts must take AbiType::Region"
    );
    assert_eq!(
        fill_ints.declared_parameters,
        vec!["INTEGER".to_owned()],
        "FillInts must keep declared INTEGER element"
    );
    table
}

fn setup_workspace(root: &Path, table: &BindingTable) -> (PathBuf, PathBuf, PathBuf) {
    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNProbeAbi0.bn"), PROBE_MODULE).expect("write module");
    fs::write(modules_dir.join("BNProbeAbi0.binding"), PROBE_BINDING).expect("write binding");
    set_owner_only_mode(root);

    let static_dir = root.join("share/bn/lib");
    fs::create_dir_all(&static_dir).expect("create share/bn/lib");

    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_mode(&provider_root);
    set_owner_only_mode(&arch_dir);

    let hash = table.interface_hash.expect("resolved hash");
    let c_path = root.join("probe_abi0.c");
    fs::write(&c_path, probe_c_source(&hash)).expect("write C source");
    let shlib = arch_dir.join(dyn_shared_lib_name("bn_probe_abi0"));
    compile_static_and_shared(&header_path(), &c_path, &static_dir, &shlib);

    let cfg_path = root.join("bnconfig.toml");
    fs::write(
        &cfg_path,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write bnconfig.toml");

    (cfg_path, arch_dir, shlib)
}

fn run_bni_mode(root: &Path, cfg_path: &Path, main_bn: &Path, expect_ok: bool) -> String {
    let mut out = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", cfg_path)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni");
    collect_mode_output("bni", &mut out, expect_ok)
}

fn compile_and_run_bnc(
    root: &Path,
    main_bn: &Path,
    bin_path: &Path,
    cfg_path: Option<&Path>,
    expect_ok: bool,
) -> String {
    let mut compile_cmd = bnc();
    compile_cmd.current_dir(root).env("BN_HOME", root);
    if cfg_path.is_some() {
        compile_cmd.arg("--dynamic-libraries");
    }
    let compiled = run(
        compile_cmd.arg(main_bn).arg("-o").arg(bin_path),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile bnc");
    assert!(
        compiled.status.success(),
        "bnc compile failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut run_cmd = Command::new(bin_path);
    run_cmd.current_dir(root).env_remove("BN_LIBRARY_PATH");
    match cfg_path {
        Some(cfg) => {
            run_cmd.env("BN_HOST_CONFIG", cfg);
        }
        None => {
            run_cmd.env_remove("BN_HOST_CONFIG");
        }
    }
    let label = if cfg_path.is_some() {
        "dynamic bnc"
    } else {
        "static bnc"
    };
    let mut out = run(&mut run_cmd, None, TOOL_TIMEOUT).expect("run bnc binary");
    collect_mode_output(label, &mut out, expect_ok)
}

fn collect_mode_output(
    label: &str,
    output: &mut support::ProcessOutput,
    expect_ok: bool,
) -> String {
    if expect_ok {
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label} stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return String::from_utf8_lossy(&output.stdout).into_owned();
    }
    output.accept_expected_status();
    assert!(!output.status.success(), "{label} unexpectedly succeeded");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn compile_and_run_three_modes(
    root: &Path,
    cfg_path: &Path,
    program_name: &str,
    expect_ok: bool,
) -> (String, String, String) {
    let main_bn = root.join(program_name);
    let bni_text = run_bni_mode(root, cfg_path, &main_bn, expect_ok);
    let static_bin = root.join(format!(
        "{program_name}.static{}",
        std::env::consts::EXE_SUFFIX
    ));
    let static_text = compile_and_run_bnc(root, &main_bn, &static_bin, None, expect_ok);
    let dyn_bin = root.join(format!(
        "{program_name}.dyn{}",
        std::env::consts::EXE_SUFFIX
    ));
    let dyn_text = compile_and_run_bnc(root, &main_bn, &dyn_bin, Some(cfg_path), expect_ok);
    (bni_text, static_text, dyn_text)
}

#[test]
fn abi0_three_mode_parity_covers_floats_regions_stops_and_multiarg_calls() {
    let dir = TestDir::new("abi0-parity").expect("create test directory");
    let root = dir.path();
    let table = resolved_probe_table();
    let (cfg_path, _, _) = setup_workspace(root, &table);

    fs::write(root.join("main.bn"), MAIN_PROGRAM).expect("write main.bn");
    let (bni_out, static_out, dyn_out) =
        compile_and_run_three_modes(root, &cfg_path, "main.bn", true);
    assert_eq!(bni_out, EXPECTED_MAIN_STDOUT, "bni stdout mismatch");
    assert_eq!(
        static_out, EXPECTED_MAIN_STDOUT,
        "static bnc stdout mismatch"
    );
    assert_eq!(dyn_out, EXPECTED_MAIN_STDOUT, "dynamic bnc stdout mismatch");

    fs::write(root.join("dot_stop.bn"), DOT_STOP_PROGRAM).expect("write dot_stop.bn");
    let (bni_err, static_err, dyn_err) =
        compile_and_run_three_modes(root, &cfg_path, "dot_stop.bn", false);
    assert!(
        bni_err.contains("VECTOR_LENGTH_MISMATCH"),
        "bni stop stderr: {bni_err}"
    );
    assert!(
        static_err.contains("VECTOR_LENGTH_MISMATCH"),
        "static stop stderr: {static_err}"
    );
    assert!(
        dyn_err.contains("VECTOR_LENGTH_MISMATCH"),
        "dyn stop stderr: {dyn_err}"
    );
}

#[test]
fn vector_versus_region_hash_mismatch_is_refused_in_bni_and_dynamic_bnc() {
    let dir = TestDir::new("abi0-hash-mismatch").expect("create test directory");
    let root = dir.path();
    let mut table = resolved_probe_table();
    let (cfg_path, _, shlib) = setup_workspace(root, &table);

    fs::write(root.join("main.bn"), MAIN_PROGRAM).expect("write main.bn");
    let dyn_bin = root.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .arg("--dynamic-libraries")
            .arg(root.join("main.bn"))
            .arg("-o")
            .arg(&dyn_bin),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile dynamic bnc");
    assert!(
        compiled.status.success(),
        "bnc compile failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    // Recompute the interface hash with `FillInts` taking read-only Vector (`INTEGER[]`)
    // instead of Region (`POINTER TO INTEGER[]`), proving the hash separates them.
    let Some(MemberBinding::Native(fill_ints)) = table.members.get_mut("FillInts") else {
        panic!("FillInts missing");
    };
    fill_ints.parameters = vec![AbiType::Vector];
    let bad_hash = bn_ir::binding::compute_interface_hash(&table, &[]);
    assert_ne!(
        bad_hash,
        table.interface_hash.expect("original hash"),
        "Region vs Vector must change bn-interface-2 hash"
    );

    let bad_c = root.join("bad_hash.c");
    fs::write(&bad_c, probe_c_source(&bad_hash)).expect("write mismatched C source");
    compile_static_and_shared(&header_path(), &bad_c, &root.join("share/bn/lib"), &shlib);

    let mut bni_refused = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", &cfg_path)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(root.join("main.bn")),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with mismatched hash");
    bni_refused.accept_expected_status();
    assert_eq!(bni_refused.status.code(), Some(2));
    let bni_stderr = String::from_utf8_lossy(&bni_refused.stderr);
    assert!(
        bni_stderr.contains("LIBRARY_LOAD_REFUSED"),
        "expected LIBRARY_LOAD_REFUSED in bni, got: {bni_stderr}"
    );

    let mut dyn_refused = run(
        Command::new(&dyn_bin)
            .current_dir(root)
            .env("BN_HOST_CONFIG", &cfg_path)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run dynamic bnc with mismatched hash");
    dyn_refused.accept_expected_status();
    assert_eq!(dyn_refused.status.code(), Some(2));
    let dyn_stderr = String::from_utf8_lossy(&dyn_refused.stderr);
    assert!(
        dyn_stderr.contains("LIBRARY_LOAD_REFUSED"),
        "expected LIBRARY_LOAD_REFUSED in dynamic bnc, got: {dyn_stderr}"
    );
}

/// Runs `requests`, one NDJSON line each, through `bni eval --session` with
/// the probe workspace at `root`, and returns the answers in order.
fn session_answers(root: &Path, cfg_path: &Path, requests: &[&str]) -> Vec<serde_json::Value> {
    session_answers_with(root, cfg_path, &[], requests)
}

/// [`session_answers`] of a session started with `options`.
fn session_answers_with(
    root: &Path,
    cfg_path: &Path,
    options: &[&str],
    requests: &[&str],
) -> Vec<serde_json::Value> {
    let input = format!("{}\n", requests.join("\n"));
    let output = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", cfg_path)
            .env_remove("BN_LIBRARY_PATH")
            .args(["eval", "--session", "--format", "json"])
            .args(options),
        Some(input.as_bytes()),
        TOOL_TIMEOUT,
    )
    .expect("run bni eval --session");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON answer per line"))
        .collect()
}

/// An interactive session loads the dynamic provider of a library a turn
/// imports, as `bni run` does, and loads it again after a reset.
#[test]
fn an_interactive_session_loads_a_dynamic_provider_and_keeps_it_across_reset() {
    let dir = TestDir::new("abi0-session").expect("create test directory");
    let root = dir.path();
    let (cfg_path, _, _) = setup_workspace(root, &resolved_probe_table());
    let answers = session_answers(
        root,
        &cfg_path,
        &[
            r#"{"action":"submit","source":"IMPORT BNProbeAbi0 AS P"}"#,
            r#"{"action":"submit","source":"LET q AS FLOAT[3] = [10.0, 20.0, 30.0]\nPRINT P.Quantile(q, 0.5)"}"#,
            r#"{"action":"reset"}"#,
            r#"{"action":"submit","source":"IMPORT BNProbeAbi0 AS P"}"#,
            r#"{"action":"submit","source":"LET d AS FLOAT[2] = [2.0, 3.0]\nPRINT P.Dot(d, d)"}"#,
        ],
    );
    assert_eq!(answers.len(), 5, "{answers:?}");
    assert_eq!(answers[1]["ok"], true, "{}", answers[1]);
    assert_eq!(answers[1]["stdout"], "20.0\n", "{}", answers[1]);
    assert_eq!(answers[4]["ok"], true, "{}", answers[4]);
    assert_eq!(answers[4]["stdout"], "13.0\n", "{}", answers[4]);
}

/// A provider the session cannot load refuses the turn with
/// `LIBRARY_LOAD_REFUSED`; the session itself goes on.
#[test]
fn an_interactive_session_refuses_a_turn_whose_provider_does_not_load() {
    let dir = TestDir::new("abi0-session-refused").expect("create test directory");
    let root = dir.path();
    let (cfg_path, _, shlib) = setup_workspace(root, &resolved_probe_table());
    fs::remove_file(&shlib).expect("remove the probe provider");
    let answers = session_answers(
        root,
        &cfg_path,
        &[
            r#"{"action":"submit","source":"IMPORT BNProbeAbi0 AS P"}"#,
            r#"{"action":"submit","source":"LET d AS FLOAT[2] = [2.0, 3.0]\nPRINT P.Dot(d, d)"}"#,
            r#"{"action":"submit","source":"PRINT 1 + 1"}"#,
        ],
    );
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[1]["ok"], false, "{}", answers[1]);
    assert!(
        answers[1].to_string().contains("LIBRARY_LOAD_REFUSED"),
        "{}",
        answers[1]
    );
    assert_eq!(answers[2]["ok"], true, "{}", answers[2]);
    assert_eq!(answers[2]["stdout"], "2\n", "{}", answers[2]);
}

/// Puts the probe library where the three modes look first: the archive is in
/// `share/bn/lib` already, and the shared object goes to the `lib` folder of
/// `bin/bni` and of an executable built in `root`.
fn install_in_native_home(root: &Path, shlib: &Path) {
    let lib = root.join("lib");
    let arch_dir = lib.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create the native home");
    set_owner_only_mode(&lib);
    set_owner_only_mode(&arch_dir);
    let installed = arch_dir.join(shlib.file_name().expect("library file name"));
    fs::copy(shlib, &installed).expect("install the shared object");
    set_owner_only_mode(&installed);
}

/// The `bni` under test, copied to `root/bin`, whose native home is `root/lib`.
fn installed_bni(root: &Path) -> Command {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("create bin");
    let installed = bin.join(format!("bni{}", std::env::consts::EXE_SUFFIX));
    if !installed.exists() {
        fs::copy(bni().get_program(), &installed).expect("install bni");
    }
    Command::new(installed)
}

/// The status, standard output and standard error of `main.bn` under
/// `--sandbox`: `bni run`, then the static and the dynamic `bnc`, each built
/// and, when the build is accepted, run. `home` is their `BN_HOME`.
fn sandboxed(
    root: &Path,
    home: &Path,
    cfg_path: &Path,
) -> [(&'static str, Option<i32>, String, String); 3] {
    let main_bn = root.join("main.bn");
    let outcome = |label, mut command: Command| {
        let output = run(
            command
                .current_dir(root)
                .env("BN_HOME", home)
                .env("BN_HOST_CONFIG", cfg_path)
                .env_remove("BN_LIBRARY_PATH"),
            None,
            TOOL_TIMEOUT,
        )
        .expect("run under --sandbox");
        let status = output.status.code();
        let texts = [&output.stdout, &output.stderr]
            .map(|bytes| String::from_utf8_lossy(bytes).trim_end().to_owned());
        let mut output = output;
        output.accept_expected_status();
        let [stdout, stderr] = texts;
        (label, status, stdout, stderr)
    };
    let options = |command: &mut Command| {
        command
            .arg("--sandbox")
            .arg("--read-root")
            .arg(root)
            .arg("--module-path")
            .arg(root.join("modules/bn"))
            .args(["--allow", "UNUSED_IMPORT"]);
    };
    let mut interpreted = installed_bni(root);
    interpreted.arg("run");
    options(&mut interpreted);
    interpreted.arg(&main_bn);
    let built = |label, flags: &[&str]| {
        let artifact = root.join(format!("sandboxed{}", std::env::consts::EXE_SUFFIX));
        let mut compile = bnc();
        options(&mut compile);
        // What the user names for one library is not the toolchain's.
        compile
            .arg("--library-path")
            .arg(root.join("share/bn/lib"))
            .args(flags)
            .arg(&main_bn)
            .arg("-o")
            .arg(&artifact);
        let compiled = outcome(label, compile);
        if compiled.1 != Some(0) {
            assert!(!artifact.exists(), "{label}: an executable was written");
            return compiled;
        }
        let ran = outcome(label, Command::new(&artifact));
        fs::remove_file(&artifact).expect("remove the executable");
        ran
    };
    [
        outcome("bni", interpreted),
        built("static bnc", &[]),
        built("dynamic bnc", &["--dynamic-libraries"]),
    ]
}

fn assert_sandbox_refusal(root: &Path, home: &Path, cfg_path: &Path, line: &str) {
    for (label, status, stdout, stderr) in sandboxed(root, home, cfg_path) {
        assert_eq!(stderr, line, "{label}");
        assert_eq!(status, Some(2), "{label}");
        assert_eq!(stdout, "", "{label}: the program ran");
    }
}

const SANDBOX_ORIGIN: &str = "error[LIBRARY_LOAD_REFUSED]: --sandbox loads native libraries only from the `lib` folder of the toolchain or of the executable, and `bn_probe_abi0` is not there: native code reaches the system without the sandbox; run without --sandbox only if you trust the library";

/// Under `--sandbox` a library named by `native_roots` or `--library-path` is
/// refused before `Start`, and the same library loads from the native home.
#[test]
fn sandbox_native_library_loads_only_from_the_native_home() {
    let dir = TestDir::new("abi0-sandbox").expect("create test directory");
    let root = dir.path();
    let (cfg_path, _, shlib) = setup_workspace(root, &resolved_probe_table());
    fs::write(root.join("main.bn"), MAIN_PROGRAM).expect("write main.bn");
    let elsewhere = root.join("home");
    fs::create_dir_all(&elsewhere).expect("create another home");

    assert_sandbox_refusal(root, &elsewhere, &cfg_path, SANDBOX_ORIGIN);

    install_in_native_home(root, &shlib);
    for (label, status, stdout, stderr) in sandboxed(root, root, &cfg_path) {
        assert_eq!(status, Some(0), "{label}: {stderr}");
        assert_eq!(stdout, EXPECTED_MAIN_STDOUT.trim_end(), "{label}");
    }
}

/// A library whose descriptor says that it runs native code of the program is
/// refused even in the native home, and even when the program only imports it.
#[test]
fn sandbox_native_library_that_runs_other_code_is_refused() {
    let dir = TestDir::new("abi0-sandbox-native").expect("create test directory");
    let root = dir.path();
    let (cfg_path, _, shlib) = setup_workspace(root, &resolved_probe_table());
    install_in_native_home(root, &shlib);
    let binding = root.join("modules/bn/BNProbeAbi0.binding");
    let text = fs::read_to_string(&binding).expect("read the descriptor");
    fs::write(&binding, format!("{text}\nuses\tNativeCode\n")).expect("write the descriptor");
    fs::write(
        root.join("main.bn"),
        "IMPORT BNProbeAbi0 AS P\n\nFUNCTION Start() AS VOID\n    PRINT \"ran\"\nEND FUNCTION\n",
    )
    .expect("write main.bn");
    let line = "error[LIBRARY_LOAD_REFUSED]: --sandbox refuses `BNProbeAbi0`: it runs native code that the program chooses, which the sandbox cannot confine; run without --sandbox only if you trust the program";
    assert_sandbox_refusal(root, root, &cfg_path, line);
}

/// A descriptor that leaves `uses NativeCode` out does not match a library
/// built with it.
#[test]
fn sandbox_native_library_mark_is_part_of_the_interface_hash() {
    let table = resolved_probe_table();
    let mut marked = table.clone();
    marked.uses.push("NativeCode".to_owned());
    let mut host = table.clone();
    host.uses.push("FileSystem".to_owned());
    let hash = |table| bn_ir::binding::compute_interface_hash(table, &[]);
    assert_ne!(hash(&marked), hash(&table));
    assert_eq!(hash(&host), hash(&table));
}

/// A session under `--sandbox` refuses the turn and goes on.
#[test]
fn sandbox_native_library_is_refused_in_a_session() {
    let dir = TestDir::new("abi0-sandbox-session").expect("create test directory");
    let root = dir.path();
    let (cfg_path, _, _) = setup_workspace(root, &resolved_probe_table());
    let turns = [
        r#"{"action":"submit","source":"IMPORT BNProbeAbi0 AS P"}"#,
        r#"{"action":"submit","source":"LET d AS FLOAT[2] = [2.0, 3.0]\nPRINT P.Dot(d, d)"}"#,
        r#"{"action":"submit","source":"PRINT 1 + 1"}"#,
    ];
    let answers = session_answers_with(root, &cfg_path, &["--sandbox"], &turns);
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[1]["ok"], false, "{}", answers[1]);
    assert!(
        answers[1]
            .to_string()
            .contains("--sandbox loads native libraries only"),
        "{}",
        answers[1]
    );
    assert_eq!(answers[2]["stdout"], "2\n", "{}", answers[2]);
}
