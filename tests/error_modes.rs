// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Replays B269 through the version-0 ABI across all three execution modes:
//! `bni`, static `bnc`, and dynamic `bnc --dynamic-libraries`.
//!
//! One real C ABI-0 provider (`BNErrorModes`, archive `bn_error_modes`) is
//! compiled both as a static archive and as a standalone shared object. The
//! same BN program triggers:
//! 1. The original B269 negative-code failure: opening a host file, closing it,
//!    writing to the closed handle so `ctx->host->file_write` returns
//!    `BN_HOST_ERR_BROKEN_PIPE` (`-6`), reporting `-6` with `Operation`,
//!    `Message` and `Cause`, and returning `-6` from `VOID OR Error`.
//! 2. Positive, negative, zero (with texts), and absent reports.
//!
//! Every mode must produce identical `Code`, `Operation`, `Message` and
//! `Cause` (language/0.7/error.md, BDFL decision, 2026-12-13).

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use bn_ir::binding::{
    AbiType, BINDING_FORMAT_VERSION, BindingTable, MemberBinding, NativeBinding, Receiver,
    ResultConvention, compute_interface_hash,
};
use support::native_provider::{
    assert_generated_header, compile_shared_provider, compile_static_provider,
    format_hash_initializer, header_path, set_owner_only_write_mode, shared_lib_name,
    static_lib_name, target_dir,
};
use support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

const MODULE_SOURCE: &str = "\
EXPORT CLASS Probe
    PUBLIC STATIC FUNCTION WriteClosed(path AS STRING) AS VOID OR Error
    PUBLIC STATIC FUNCTION ReportCode(code AS INTEGER, withReport AS BOOLEAN) AS VOID OR Error
    PUBLIC STATIC FUNCTION ReportValue(code AS INTEGER, withReport AS BOOLEAN) AS INTEGER OR Error
    PUBLIC STATIC FUNCTION DirtySuccess() AS VOID OR Error
END CLASS
";

const BINDING_SOURCE: &str = "\
binding\t2
abi\t0
archive\tbn_error_modes
uses\tFileSystem
symbol\tProbe.WriteClosed\tbn_error_modes_write_closed
symbol\tProbe.ReportCode\tbn_error_modes_report_code
symbol\tProbe.ReportValue\tbn_error_modes_report_value
symbol\tProbe.DirtySuccess\tbn_error_modes_dirty_success
";

const PROGRAM_SOURCE: &str = "\
IMPORT BNErrorModes AS Modes

FUNCTION Show(label AS STRING, outcome AS VOID OR Error) AS VOID
    IF outcome IS Error THEN
        PRINT label, outcome.Code, outcome.Operation, outcome.Message, outcome.Cause
    ELSE
        PRINT label, \"no-error\"
    END IF
END FUNCTION

FUNCTION ShowValue(label AS STRING, outcome AS INTEGER OR Error) AS VOID
    IF outcome IS Error THEN
        PRINT label, outcome.Code, outcome.Operation, outcome.Message, outcome.Cause
    ELSE
        PRINT label, \"value\", outcome
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    Show(\"b269-closed\", Modes.Probe.WriteClosed(\"probe.txt\"))
    Show(\"positive\", Modes.Probe.ReportCode(32, TRUE))
    Show(\"negative\", Modes.Probe.ReportCode(-6, TRUE))
    Show(\"zero\", Modes.Probe.ReportCode(0, TRUE))
    Show(\"dirty-ok\", Modes.Probe.DirtySuccess())
    Show(\"absent-neg\", Modes.Probe.ReportCode(-6, FALSE))
    Show(\"absent-pos\", Modes.Probe.ReportCode(5, FALSE))
    ShowValue(\"val-positive\", Modes.Probe.ReportValue(32, TRUE))
    ShowValue(\"val-negative\", Modes.Probe.ReportValue(-6, TRUE))
    ShowValue(\"val-absent\", Modes.Probe.ReportValue(-6, FALSE))
END FUNCTION
";

const EXPECTED_OUTPUT: &str = concat!(
    "b269-closed 1 BNErrorModes.Probe.WriteClosed closed host handle host returned broken pipe\n",
    "positive 32 BNErrorModes.Probe.ReportCode reported code chosen by the caller\n",
    "negative 1 BNErrorModes.Probe.ReportCode reported code chosen by the caller\n",
    "zero 1 BNErrorModes.Probe.ReportCode reported code chosen by the caller\n",
    "dirty-ok no-error\n",
    "absent-neg 1   \n",
    "absent-pos 1   \n",
    "val-positive 32 BNErrorModes.Probe.ReportValue reported code chosen by the caller\n",
    "val-negative 1 BNErrorModes.Probe.ReportValue reported code chosen by the caller\n",
    "val-absent 1   \n",
);

fn provider_table() -> BindingTable {
    let mut table = BindingTable {
        version: BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: "bn_error_modes".to_owned(),
        ..BindingTable::default()
    };
    table.members.insert(
        "Probe.WriteClosed".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_error_modes_write_closed".to_owned(),
            parameters: vec![AbiType::String],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    table.members.insert(
        "Probe.ReportCode".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_error_modes_report_code".to_owned(),
            parameters: vec![AbiType::Int32, AbiType::Boolean],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    table.members.insert(
        "Probe.ReportValue".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_error_modes_report_value".to_owned(),
            parameters: vec![AbiType::Int32, AbiType::Boolean],
            result: ResultConvention::ValueOrError(AbiType::Int64),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        }),
    );
    table.members.insert(
        "Probe.DirtySuccess".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_error_modes_dirty_success".to_owned(),
            parameters: Vec::new(),
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    table
}

fn provider_c_source(hash: &[u8; 32]) -> String {
    let hash_init = format_hash_initializer(hash);
    format!(
        r#"
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include "bn_abi.h"

#ifdef _WIN32
#define BN_EXPORT __declspec(dllexport)
#else
#define BN_EXPORT __attribute__((visibility("default")))
#endif

static char OP_WRITE_CLOSED[] = "BNErrorModes.Probe.WriteClosed";
static char MSG_CLOSED[] = "closed host handle";
static char CAUSE_BROKEN_PIPE[] = "host returned broken pipe";
static char MSG_UNEXPECTED[] = "unexpected host status";
static char CAUSE_UNEXPECTED[] = "expected broken pipe";

static char OP_REPORT_CODE[] = "BNErrorModes.Probe.ReportCode";
static char OP_REPORT_VALUE[] = "BNErrorModes.Probe.ReportValue";
static char OP_STALE[] = "stale.op";
static char MSG_STALE[] = "stale message";
static char CAUSE_STALE[] = "stale cause";
static char MSG_REPORTED[] = "reported code";
static char CAUSE_CALLER[] = "chosen by the caller";

static void write_report(const bn_ctx *ctx, int32_t code, char *op, char *msg, char *cause) {{
    if (ctx != NULL && ctx->report != NULL) {{
        ctx->report->code = code;
        ctx->report->operation = op;
        ctx->report->message = msg;
        ctx->report->cause = cause;
    }}
}}

/* Replays the original B269 trigger: opens a host file, writes, closes it,
 * writes to the closed handle so file_write returns BN_HOST_ERR_BROKEN_PIPE
 * (-6), reports that negative code directly and returns it. */
BN_EXPORT int32_t bn_error_modes_write_closed(const bn_ctx *ctx, const char *path) {{
    if (!BN_HOST_HAS_SLOT(ctx, file_open) || !BN_HOST_HAS_SLOT(ctx, file_write) ||
        !BN_HOST_HAS_SLOT(ctx, file_close) || !BN_HOST_HAS_SLOT(ctx, string_bytes)) {{
        write_report(ctx, 99, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 99;
    }}
    const uint8_t *path_bytes = NULL;
    uint64_t path_len = 0;
    if (ctx->host->string_bytes(ctx->host_context, path, &path_bytes, &path_len) != 0 ||
        path_len == 0 || path_len > 1023) {{
        write_report(ctx, 98, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 98;
    }}
    char path_buf[1024];
    memcpy(path_buf, path_bytes, (size_t)path_len);
    path_buf[path_len] = '\0';

    uint64_t handle = 0;
    if (ctx->host->file_open(ctx->host_context, path_buf, BN_FILE_OPEN_WRITE, &handle) != 0) {{
        write_report(ctx, 97, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 97;
    }}
    const uint8_t payload[] = "ok";
    if (ctx->host->file_write(ctx->host_context, handle, payload, 2) != 0) {{
        (void)ctx->host->file_close(ctx->host_context, handle);
        write_report(ctx, 96, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 96;
    }}
    if (ctx->host->file_close(ctx->host_context, handle) != 0) {{
        write_report(ctx, 95, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 95;
    }}
    int32_t status = ctx->host->file_write(ctx->host_context, handle, payload, 2);
    if (status != BN_HOST_ERR_BROKEN_PIPE) {{
        write_report(ctx, 94, OP_WRITE_CLOSED, MSG_UNEXPECTED, CAUSE_UNEXPECTED);
        return 94;
    }}
    write_report(ctx, status, OP_WRITE_CLOSED, MSG_CLOSED, CAUSE_BROKEN_PIPE);
    return status;
}}

BN_EXPORT int32_t bn_error_modes_report_code(const bn_ctx *ctx, int32_t code, int32_t with_report) {{
    if (with_report != 0) {{
        write_report(ctx, code, OP_REPORT_CODE, MSG_REPORTED, CAUSE_CALLER);
    }}
    return code != 0 ? code : 7;
}}

BN_EXPORT int32_t bn_error_modes_report_value(const bn_ctx *ctx, int32_t code, int32_t with_report, int64_t *out) {{
    if (out != NULL) {{
        *out = 0;
    }}
    if (with_report != 0) {{
        write_report(ctx, code, OP_REPORT_VALUE, MSG_REPORTED, CAUSE_CALLER);
    }}
    return code != 0 ? code : 7;
}}

/* Writes a report into ctx->report while returning 0 (success), so bnc adopts
 * it into LAST_ERROR even though the call succeeded. The next failing call
 * without a report must not inherit this stale report. */
BN_EXPORT int32_t bn_error_modes_dirty_success(const bn_ctx *ctx) {{
    write_report(ctx, 99, OP_STALE, MSG_STALE, CAUSE_STALE);
    return 0;
}}

BN_EXPORT const bn_library_info bn_error_modes_library_info = {{ 0u, {{{hash_init}}} }};
"#
    )
}

#[track_caller]
fn run_bni_mode(
    root: &std::path::Path,
    config_path: &std::path::Path,
    main_bn: &std::path::Path,
) -> String {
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

#[track_caller]
fn run_static_bnc_mode(
    root: &std::path::Path,
    static_lib_dir: &std::path::Path,
    main_bn: &std::path::Path,
) -> String {
    let binary = root.join(format!("app_static{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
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
    let out = run(Command::new(&binary).current_dir(root), None, TOOL_TIMEOUT)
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
fn run_dynamic_bnc_mode(
    root: &std::path::Path,
    config_path: &std::path::Path,
    main_bn: &std::path::Path,
) -> String {
    let binary = root.join(format!("app_dynamic{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(root)
            .env("BN_HOME", root)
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

#[test]
fn b269_and_report_codes_match_across_bni_static_bnc_and_dynamic_bnc() {
    let header = header_path();
    assert_generated_header(&header);

    let dir = TestDir::new("error-modes").expect("create error-modes dir");
    let root = dir.path();
    set_owner_only_write_mode(root);

    let modules_dir = root.join("modules/bn");
    fs::create_dir_all(&modules_dir).expect("create modules/bn");
    fs::write(modules_dir.join("BNErrorModes.bn"), MODULE_SOURCE).expect("write module");
    fs::write(modules_dir.join("BNErrorModes.binding"), BINDING_SOURCE).expect("write binding");
    let main_bn = root.join("main.bn");
    fs::write(&main_bn, PROGRAM_SOURCE).expect("write main.bn");

    let table = provider_table();
    let hash = compute_interface_hash(&table, &[]);
    let c_source = provider_c_source(&hash);

    // Build standalone shared object for `bni` and `bnc --dynamic-libraries`.
    let provider_root = root.join("providers");
    let arch_dir = provider_root.join(target_dir());
    fs::create_dir_all(&arch_dir).expect("create provider arch dir");
    set_owner_only_write_mode(&provider_root);
    set_owner_only_write_mode(&arch_dir);
    let shlib = arch_dir.join(shared_lib_name("bn_error_modes"));
    compile_shared_provider(&header, &root.join("error_modes_dyn.c"), &c_source, &shlib);

    // Build static archive from the exact same C source for static `bnc`.
    let static_lib_dir = root.join("static_lib");
    fs::create_dir_all(&static_lib_dir).expect("create static_lib dir");
    let archive = static_lib_dir.join(static_lib_name("bn_error_modes"));
    compile_static_provider(
        &header,
        &root.join("error_modes_static.c"),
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

    let bni_stdout = run_bni_mode(root, &config_path, &main_bn);
    let static_stdout = run_static_bnc_mode(root, &static_lib_dir, &main_bn);
    let dynamic_stdout = run_dynamic_bnc_mode(root, &config_path, &main_bn);

    assert_eq!(bni_stdout, EXPECTED_OUTPUT, "bni stdout mismatch");
    assert_eq!(static_stdout, EXPECTED_OUTPUT, "static bnc stdout mismatch");
    assert_eq!(
        dynamic_stdout, EXPECTED_OUTPUT,
        "dynamic bnc stdout mismatch"
    );
    assert_eq!(bni_stdout, static_stdout, "bni vs static bnc");
    assert_eq!(bni_stdout, dynamic_stdout, "bni vs dynamic bnc");
}
