// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that repeated diagnostics and message texts consolidated under
//! `CORE-TEXT-1` preserve their localized output, that shared constructors in
//! `bn_diag` match the expected schemas, and that `tests/shared_logic.allow`
//! retains zero `literal` exemptions.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::time::Duration;

use bn_diag::{DiagId, Diagnostic};
use bn_source::{Position, Revision, SourceId, Span};
use support::{TestDir, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn dummy_span() -> Span {
    let pos = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: pos,
        end: pos,
    }
}

#[test]
fn shared_logic_allowlist_has_no_literal_exemptions() {
    let allowlist = fs::read_to_string(workspace_root().join("tests/shared_logic.allow"))
        .expect("read shared_logic.allow");
    for line in allowlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        assert!(
            !trimmed.starts_with("literal\t"),
            "unexpected literal exemption in shared_logic.allow: {trimmed}"
        );
    }
}

#[test]
fn consolidated_catalog_texts_render_expected_output() {
    assert_eq!(
        bn_catalog::console::CODE_HOST_CAPABILITY_UNAVAILABLE,
        "HOST_CAPABILITY_UNAVAILABLE"
    );
    assert_eq!(
        bn_catalog::fill(
            "net",
            "msg.datagram_size_range",
            &[("maximum", &1400), ("length", &2048)],
        ),
        "a datagram holds 0..1400 bytes; got 2048"
    );
    assert_eq!(
        bn_catalog::text("net", "action.tcp_read"),
        "read from the TCP stream"
    );
    assert_eq!(
        bn_catalog::fill(
            "config",
            "policy.config_invalid",
            &[("error", &"invalid ceiling")],
        ),
        "error[CONFIG_INVALID]: invalid ceiling"
    );
    assert_eq!(
        bn_catalog::fill(
            "cli",
            "log.diagnostic_position",
            &[
                ("code", &"E0100"),
                ("source", &1),
                ("line", &2),
                ("column", &3),
            ],
        ),
        "code=E0100 source=1 line=2 column=3"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.field_id_absent"),
        "field ID is absent from the name table"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.result_overflows_integer"),
        "result does not fit INTEGER"
    );
    assert_eq!(
        bn_catalog::text("frontend", "msg.current_declaration_or_statement"),
        "the current declaration or statement"
    );
    assert_eq!(
        bn_catalog::fill(
            "modules",
            "msg.host_function_unavailable",
            &[("name", &"HOST.Clock.Unknown")],
        ),
        "host function 'HOST.Clock.Unknown' is not available"
    );
    assert_eq!(
        bn_llvm::POLICY_FILESYSTEM_ROOT_SYMBOL,
        "bn_rt_policy_filesystem_root"
    );
}

#[test]
fn shared_diagnostic_constructors_match_registered_schemas() {
    let span = dummy_span();

    let single = Diagnostic::single_text(
        DiagId::HOST_CAPABILITY_UNAVAILABLE,
        "host function 'HOST.Env.Nope' is not available",
        span,
    );
    assert_eq!(single.code, DiagId::HOST_CAPABILITY_UNAVAILABLE.code());
    assert!(
        single.message.contains("HOST.Env.Nope"),
        "unexpected single_text message: {}",
        single.message
    );
    assert!(
        Diagnostic::try_single_text(
            DiagId::HOST_CAPABILITY_UNAVAILABLE,
            "host function 'HOST.Env.Nope' is not available",
            span,
        )
        .is_some(),
        "try_single_text must accept single-Text schemas"
    );
    assert!(
        Diagnostic::try_single_text(DiagId::TYPE_MISMATCH, "mismatch", span).is_none(),
        "try_single_text must reject multi-argument schemas without panicking"
    );

    let missing = Diagnostic::name_not_found("Foo", "expression", span);
    assert_eq!(missing.code, DiagId::NAME_NOT_FOUND.code());
    assert!(
        missing.message.contains("Foo"),
        "unexpected name_not_found message: {}",
        missing.message
    );

    let oob = Diagnostic::index_out_of_bounds(5, 3, "region", span);
    assert_eq!(oob.code, DiagId::INDEX_OUT_OF_BOUNDS.code());
    assert!(
        oob.message.contains('5') && oob.message.contains('3'),
        "unexpected index_out_of_bounds message: {}",
        oob.message
    );

    let mismatch = Diagnostic::type_mismatch("INTEGER", "STRING", "assignment", span);
    assert_eq!(mismatch.code, DiagId::TYPE_MISMATCH.code());
    assert!(
        mismatch.message.contains("INTEGER") && mismatch.message.contains("STRING"),
        "unexpected type_mismatch message: {}",
        mismatch.message
    );
}

#[test]
fn bni_run_with_invalid_host_config_prints_catalog_config_invalid_line() {
    let dir = TestDir::new("core-text-config").expect("create test dir");
    let main_bn = dir.join("main.bn");
    fs::write(&main_bn, "FUNCTION Start() AS VOID\nEND FUNCTION\n").expect("write main.bn");
    let bad_cfg = dir.join("bad.toml");
    fs::write(&bad_cfg, "not valid toml = [[\n").expect("write bad.toml");

    let mut out = run(
        bni()
            .current_dir(dir.path())
            .env("BN_HOST_CONFIG", &bad_cfg)
            .arg("run")
            .arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni with invalid config");
    out.accept_expected_status();
    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit 2, got {:?}: stdout={}",
        out.status,
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("error[CONFIG_INVALID]: "),
        "expected CONFIG_INVALID prefix, got: {stderr}"
    );
}
