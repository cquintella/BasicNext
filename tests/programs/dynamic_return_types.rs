// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! End-to-end parity test for dynamically loaded ABI-0 providers returning
//! cross-class handles, `DATE`/`TIME`, narrow/unsigned integers, `FLOAT32`,
//! widened `INTEGER` stops, and typed numeric overloads (`ABS_BYTE`, etc.).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const MODULE_SOURCE: &str = "\
EXPORT CLASS Child EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER)
    END FUNCTION
    PUBLIC FUNCTION Read() AS INTEGER
    END FUNCTION
END CLASS

EXPORT CLASS Parent EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER)
    END FUNCTION
    PUBLIC FUNCTION MakeChild() AS Child
    END FUNCTION
END CLASS

EXPORT FUNCTION MakeDate() AS DATE
END FUNCTION
EXPORT FUNCTION MakeTime() AS TIME
END FUNCTION
EXPORT FUNCTION MakeDateStop() AS DATE
END FUNCTION
EXPORT FUNCTION MakeTimeStop() AS TIME
END FUNCTION
EXPORT FUNCTION MakeByte() AS BYTE
END FUNCTION
EXPORT FUNCTION MakeInt8() AS INT8
END FUNCTION
EXPORT FUNCTION MakeInt16() AS INT16
END FUNCTION
EXPORT FUNCTION MakeUint16() AS UINT16
END FUNCTION
EXPORT FUNCTION MakeUint32() AS UINT32
END FUNCTION
EXPORT FUNCTION MakeUint64() AS UINT64
END FUNCTION
EXPORT FUNCTION MakeInt32Stop() AS INTEGER
END FUNCTION
EXPORT FUNCTION MakeFloat32() AS FLOAT32
END FUNCTION
EXPORT FUNCTION ABS(value AS FLOAT) AS FLOAT
END FUNCTION
";

const BINDING_SOURCE: &str = "\
binding\t2
abi\t0
archive\tbn_dyn_types
stop\tMakeDateStop\tFORMAT_OUT_OF_RANGE
stop\tMakeTimeStop\tFORMAT_OUT_OF_RANGE
stop\tMakeInt32Stop\tNUMERIC_OVERFLOW
native\tABS_BYTE\tbn_dyn_types_abs_byte\tstatic\ti64\ti64
native\tABS_INT8\tbn_dyn_types_abs_int8\tstatic\ti64\ti64
native\tABS_FLOAT32\tbn_dyn_types_abs_float32\tstatic\tf64\tf64
";

const PROGRAM_SOURCE: &str = "\
IMPORT BNDynTypes AS T

FUNCTION Start() AS VOID
    LET p AS T.Parent = NEW T.Parent(41)
    LET c AS T.Child OR NULL = p.MakeChild()
    PRINT \"child_is_child\", c IS T.Child
    PRINT \"child_is_null\", c IS NULL
    IF c IS T.Child THEN
        PRINT \"child_read\", c.Read()
    END IF

    LET d AS DATE OR INTEGER = T.MakeDate()
    IF d IS DATE THEN
        PRINT \"date_is TRUE\", d
    ELSE
        PRINT \"date_is FALSE\"
    END IF
    LET t AS TIME OR INTEGER = T.MakeTime()
    IF t IS TIME THEN
        PRINT \"time_is TRUE\", t
    ELSE
        PRINT \"time_is FALSE\"
    END IF
    LET ds AS DATE OR INTEGER = T.MakeDateStop()
    IF ds IS DATE THEN
        PRINT \"date_stop_is TRUE\", ds
    ELSE
        PRINT \"date_stop_is FALSE\"
    END IF
    LET ts AS TIME OR INTEGER = T.MakeTimeStop()
    IF ts IS TIME THEN
        PRINT \"time_stop_is TRUE\", ts
    ELSE
        PRINT \"time_stop_is FALSE\"
    END IF

    LET b AS BYTE OR INT64 = T.MakeByte()
    PRINT \"byte_is\", b IS BYTE, b
    LET i8 AS INT8 OR INT64 = T.MakeInt8()
    PRINT \"int8_is\", i8 IS INT8, i8
    LET i16 AS INT16 OR INT64 = T.MakeInt16()
    PRINT \"int16_is\", i16 IS INT16, i16
    LET u16 AS UINT16 OR INT64 = T.MakeUint16()
    PRINT \"uint16_is\", u16 IS UINT16, u16
    LET u32 AS UINT32 OR INT64 = T.MakeUint32()
    PRINT \"uint32_is\", u32 IS UINT32, u32
    LET u64 AS UINT64 OR INT64 = T.MakeUint64()
    PRINT \"uint64_is\", u64 IS UINT64, u64
    LET i32s AS INTEGER OR INT64 = T.MakeInt32Stop()
    PRINT \"int32_stop_is\", i32s IS INTEGER, i32s
    LET f32 AS FLOAT32 OR FLOAT64 = T.MakeFloat32()
    PRINT \"float32_is\", f32 IS FLOAT32, f32

    LET ub AS BYTE = 7
    LET ab AS BYTE OR INT64 = T.ABS(ub)
    PRINT \"abs_byte_is\", ab IS BYTE, ab
    LET s8 AS INT8 = -9
    LET a8 AS INT8 OR INT64 = T.ABS(s8)
    PRINT \"abs_int8_is\", a8 IS INT8, a8
    LET sf AS FLOAT32 = -2.5
    LET af AS FLOAT32 OR FLOAT64 = T.ABS(sf)
    PRINT \"abs_float32_is\", af IS FLOAT32, af
END FUNCTION
";

const EXPECTED_STDOUT: &str = "\
child_is_child TRUE
child_is_null FALSE
child_read 42
date_is TRUE 2026-12-08
time_is TRUE 12:34:56.000
date_stop_is TRUE 2026-12-08
time_stop_is TRUE 12:34:56.000
byte_is TRUE 200
int8_is TRUE -42
int16_is TRUE -1234
uint16_is TRUE 60000
uint32_is TRUE 3000000000
uint64_is TRUE 18446744073709551615
int32_stop_is TRUE 77
float32_is TRUE 1.5
abs_byte_is TRUE 7
abs_int8_is TRUE 9
abs_float32_is TRUE 2.5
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

fn set_owner_only_write_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn provider_c_source(hash: &[u8; 32]) -> String {
    let hash_init = hash
        .iter()
        .map(|byte| format!("0x{byte:02x}u"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"#include <stdint.h>
#include <stdlib.h>
#include "bn_abi.h"

#ifdef _WIN32
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif

typedef struct {{ int32_t value; }} box_t;

static void destroy_box(void *payload) {{
    free(payload);
}}

BN_EXPORT void bn_dyn_types_child_destroy(void *payload) {{ destroy_box(payload); }}
BN_EXPORT void bn_dyn_types_parent_destroy(void *payload) {{ destroy_box(payload); }}

static uint64_t alloc_box(const bn_ctx *ctx, const char *cls, void (*dtor)(void *), int32_t v) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_register == NULL) {{
        return 0;
    }}
    box_t *b = (box_t *)malloc(sizeof(box_t));
    if (b == NULL) {{
        return 0;
    }}
    b->value = v;
    uint64_t h = ctx->host->arc_register(ctx->host_context, cls, b, dtor);
    if (h == 0) {{
        free(b);
    }}
    return h;
}}

BN_EXPORT uint64_t bn_dyn_types_child_new(const bn_ctx *ctx, int32_t v) {{
    return alloc_box(ctx, "BNDynTypes.Child", bn_dyn_types_child_destroy, v);
}}

BN_EXPORT int32_t bn_dyn_types_child_read(const bn_ctx *ctx, uint64_t handle) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {{
        return -1;
    }}
    box_t *b = (box_t *)ctx->host->arc_resolve(ctx->host_context, handle, "BNDynTypes.Child");
    return b != NULL ? b->value : -1;
}}

BN_EXPORT uint64_t bn_dyn_types_parent_new(const bn_ctx *ctx, int32_t v) {{
    return alloc_box(ctx, "BNDynTypes.Parent", bn_dyn_types_parent_destroy, v);
}}

BN_EXPORT uint64_t bn_dyn_types_parent_make_child(const bn_ctx *ctx, uint64_t handle) {{
    if (ctx == NULL || ctx->host == NULL || ctx->host->arc_resolve == NULL) {{
        return 0;
    }}
    box_t *p = (box_t *)ctx->host->arc_resolve(ctx->host_context, handle, "BNDynTypes.Parent");
    if (p == NULL) {{
        return 0;
    }}
    return alloc_box(ctx, "BNDynTypes.Child", bn_dyn_types_child_destroy, p->value + 1);
}}

// 2026-12-08 is 20795 days since 1970-01-01; 12:34:56.000 is 45296000 ms since midnight.
BN_EXPORT int32_t bn_dyn_types_make_date(const bn_ctx *ctx) {{ (void)ctx; return 20795; }}
BN_EXPORT int32_t bn_dyn_types_make_time(const bn_ctx *ctx) {{ (void)ctx; return 45296000; }}
BN_EXPORT int32_t bn_dyn_types_make_date_stop(const bn_ctx *ctx, int64_t *out) {{
    (void)ctx; *out = 20795; return 0;
}}
BN_EXPORT int32_t bn_dyn_types_make_time_stop(const bn_ctx *ctx, int64_t *out) {{
    (void)ctx; *out = 45296000; return 0;
}}
BN_EXPORT int64_t bn_dyn_types_make_byte(const bn_ctx *ctx) {{ (void)ctx; return 200; }}
BN_EXPORT int64_t bn_dyn_types_make_int8(const bn_ctx *ctx) {{ (void)ctx; return -42; }}
BN_EXPORT int64_t bn_dyn_types_make_int16(const bn_ctx *ctx) {{ (void)ctx; return -1234; }}
BN_EXPORT int64_t bn_dyn_types_make_uint16(const bn_ctx *ctx) {{ (void)ctx; return 60000; }}
BN_EXPORT int64_t bn_dyn_types_make_uint32(const bn_ctx *ctx) {{ (void)ctx; return 3000000000LL; }}
BN_EXPORT int64_t bn_dyn_types_make_uint64(const bn_ctx *ctx) {{ (void)ctx; return (int64_t)UINT64_MAX; }}
BN_EXPORT int32_t bn_dyn_types_make_int32_stop(const bn_ctx *ctx, int64_t *out) {{
    (void)ctx; *out = 77; return 0;
}}
BN_EXPORT double bn_dyn_types_make_float32(const bn_ctx *ctx) {{ (void)ctx; return 1.5; }}
BN_EXPORT double bn_dyn_types_abs(const bn_ctx *ctx, double v) {{ (void)ctx; return v < 0.0 ? -v : v; }}
BN_EXPORT int64_t bn_dyn_types_abs_byte(const bn_ctx *ctx, int64_t v) {{ (void)ctx; return v; }}
BN_EXPORT int64_t bn_dyn_types_abs_int8(const bn_ctx *ctx, int64_t v) {{ (void)ctx; return v < 0 ? -v : v; }}
BN_EXPORT double bn_dyn_types_abs_float32(const bn_ctx *ctx, double v) {{ (void)ctx; return v < 0.0 ? -v : v; }}

BN_EXPORT const bn_library_info bn_dyn_types_library_info = {{ 0u, {{{hash_init}}} }};
"#
    )
}

fn compile_shared_provider(
    header: &Path,
    source_path: &Path,
    source_text: &str,
    output_path: &Path,
) {
    fs::write(source_path, source_text).expect("write provider C source");
    let cc_bin = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    let include = header.parent().expect("header directory");
    let mut cmd = Command::new(&cc_bin);
    cmd.args(["-Wall", "-Werror", "-shared"]);
    if !cfg!(windows) {
        cmd.arg("-fPIC");
    }
    cmd.arg("-I")
        .arg(include)
        .arg(source_path)
        .arg("-o")
        .arg(output_path);
    let out = cmd.output().expect("compile shared provider");
    assert!(
        out.status.success(),
        "failed to compile shared provider {}: {}",
        output_path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    set_owner_only_write_mode(output_path);
}

fn run_compiled_dynamic(root: &Path, main_bn: &Path, config: &Path) -> String {
    let exe = root.join(format!("dyn_types_app{}", std::env::consts::EXE_SUFFIX));
    let built = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
            .arg("--dynamic-libraries")
            .arg(main_bn)
            .arg("-o")
            .arg(&exe),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile with bnc --dynamic-libraries");
    assert!(
        built.status.success(),
        "bnc --dynamic-libraries failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = run(
        Command::new(&exe)
            .current_dir(root)
            .env("BN_HOST_CONFIG", config)
            .env_remove("BN_LIBRARY_PATH"),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled dynamic executable");
    assert!(
        output.status.success(),
        "compiled dynamic executable failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn run_interpreted_dynamic(root: &Path, main_bn: &Path, config: &Path) -> String {
    let output = run(
        bni()
            .current_dir(root)
            .env("BN_HOME", root)
            .env("BN_HOST_CONFIG", config)
            .env_remove("BN_LIBRARY_PATH")
            .arg("run")
            .arg(main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with dynamic provider");
    assert!(
        output.status.success(),
        "bni dynamic provider failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn dynamic_provider_preserves_cross_class_handles_and_declared_return_types_on_both_backends() {
    let header = header_path();
    assert!(header.is_file(), "bn_abi.h missing at {}", header.display());

    let dir = TestDir::new("dyn-return-types").expect("create test directory");
    let root = dir.path();
    set_owner_only_write_mode(root);

    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    let mod_path = modules_dir.join("BNDynTypes.bn");
    let bind_path = modules_dir.join("BNDynTypes.binding");
    fs::write(&mod_path, MODULE_SOURCE).expect("write BNDynTypes.bn");
    fs::write(&bind_path, BINDING_SOURCE).expect("write BNDynTypes.binding");

    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM_SOURCE).expect("write main.bn");

    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let extras = vec![bn_frontend::module_graph::ModuleRoot {
        path: modules_dir,
        provenance: bn_frontend::module_graph::RootProvenance::CliFlag,
    }];
    let analyzed = bn_frontend::prepare::analyze_entry(
        &main_bn,
        &mut session,
        &std::collections::BTreeMap::new(),
        &extras,
    )
    .expect("analyze main.bn against BNDynTypes");
    let hash = analyzed
        .graph
        .modules
        .iter()
        .find_map(|m| m.binding.as_ref().and_then(|b| b.interface_hash))
        .expect("resolved BNDynTypes table carries interface_hash");

    let providers_root = root.join("providers");
    let arch_dir = providers_root.join(dyn_target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&providers_root);
    set_owner_only_write_mode(&arch_dir);

    let shlib = arch_dir.join(dyn_shared_lib_name("bn_dyn_types"));
    compile_shared_provider(
        &header,
        &root.join("dyn_types.c"),
        &provider_c_source(&hash),
        &shlib,
    );

    let config = root.join("bnconfig.toml");
    fs::write(
        &config,
        "[host.libraries]\nnative_roots = [\"providers\"]\n",
    )
    .expect("write bnconfig.toml");

    let compiled_stdout = run_compiled_dynamic(root, &main_bn, &config);
    assert_eq!(
        compiled_stdout, EXPECTED_STDOUT,
        "bnc --dynamic-libraries stdout"
    );
    let interpreted_stdout = run_interpreted_dynamic(root, &main_bn, &config);
    assert_eq!(
        interpreted_stdout, EXPECTED_STDOUT,
        "bni dynamic provider stdout must match bnc --dynamic-libraries"
    );
}
