// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Integration tests of the `bni` executable relocated verbatim from the
//! root `tests/cli.rs`: the command words are
//! unchanged, only the binary and the working directory differ.

// Multi-line raw-string BN program templates read more clearly with named
// placeholders than with inlined path expressions.
#![allow(clippy::uninlined_format_args)]
#![allow(clippy::map_unwrap_or)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, Read, Write},
    process::{Command, Stdio},
};

mod common;
use common::TestDirectory;

const WORKSPACE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Runs `bni` from the workspace root (the fixtures use workspace-relative
/// paths; crate integration tests start in the crate directory).
fn bni() -> Command {
    let _ = std::env::set_current_dir(WORKSPACE);
    let path = std::env::var_os("BN_INTERPRETER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_bni")));
    let mut command = Command::new(path);
    command.current_dir(WORKSPACE);
    command
}

/// Compiles the deterministic exec helper into `dir` and returns its path.
fn compile_exec_helper(dir: &std::path::Path) -> std::path::PathBuf {
    let helper = dir.join("helper");
    let status = Command::new("rustc")
        .current_dir(WORKSPACE)
        .args(["--edition=2021", "tests/fixtures/host_exec_helper.rs", "-o"])
        .arg(&helper)
        .status()
        .expect("compile host exec helper");
    assert!(status.success(), "rustc must build host_exec_helper");
    helper
}

/// 0.6.1 S1': prefix yields the new value, postfix the old value; the
/// expected lines are the ones fixed in `language/0.7/0.7.md`.
#[test]
fn increment_expressions_yield_new_value_prefix_and_old_value_postfix() {
    let output = bni()
        .args(["run", "tests/grammar/valid/increment-expression.bn"])
        .output()
        .expect("run increment fixture");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "101\n101\n102\n101\n101\n100\n200 101\n204 102\n0 2\n20 18 18\n"
    );
    let overflow = bni()
        .args(["eval", "LET x AS INT8 = 127\nPRINT x++"])
        .output()
        .expect("run overflow eval");
    assert_eq!(overflow.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&overflow.stderr).contains("NUMERIC_OVERFLOW"));
    assert!(
        overflow.stdout.is_empty(),
        "postfix overflow must not yield the old value"
    );
}

#[test]
fn implicit_run_executes_file_directly() {
    let explicit = bni()
        .args(["run", "examples/hello.bn"])
        .output()
        .expect("run bni explicit");
    let implicit = bni()
        .args(["examples/hello.bn"])
        .output()
        .expect("run bni implicit");
    assert_eq!(explicit.status.code(), Some(0));
    assert_eq!(implicit.status.code(), Some(0));
    assert_eq!(explicit.stdout, implicit.stdout);
}

#[test]
fn implicit_run_passes_program_arguments() {
    let explicit = bni()
        .args(["run", "examples/hello.bn", "--", "alpha", "beta"])
        .output()
        .expect("run bni explicit with args");
    let implicit = bni()
        .args(["examples/hello.bn", "--", "alpha", "beta"])
        .output()
        .expect("run bni implicit with args");
    assert_eq!(explicit.status.code(), Some(0));
    assert_eq!(implicit.status.code(), Some(0));
    assert_eq!(explicit.stdout, implicit.stdout);
}

#[test]
fn eval_json_owns_both_process_channels_even_with_verbosity() {
    let output = bni()
        .args(["eval", "-vv", "--format", "json", "PRINT 1"])
        .output()
        .expect("run bn eval JSON");
    assert_eq!(output.status.code(), Some(0));
    assert!(
        output.stderr.is_empty(),
        "stderr leaked: {:?}",
        output.stderr
    );
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["stdout"], "1\n");
    assert_eq!(envelope["diagnostics"].as_array().map(Vec::len), Some(0));
}

#[test]
fn eval_json_wraps_late_environment_policy_errors() {
    let output = bni()
        .args(["eval", "--format", "json", "PRINT 1"])
        .env("BN_FS_POLICY", "invalid-policy")
        .output()
        .expect("run bn eval with invalid policy");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stderr.is_empty());
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["diagnostics"][0]["code"], "CONFIG_INVALID");
}

#[test]
fn eval_promotes_only_top_level_start_and_reports_one_warning() {
    let program = "FUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n";
    let output = bni()
        .args(["eval", "--format", "json", program])
        .output()
        .expect("eval program");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["stdout"], "1\n");
    assert_eq!(envelope["diagnostics"].as_array().map(Vec::len), Some(1));
    assert_eq!(envelope["diagnostics"][0]["code"], "EVAL_START_PROMOTED");

    let nested =
        "CLASS C\n    FUNCTION Start() AS VOID\n        PRINT 1\n    END FUNCTION\nEND CLASS\n";
    let nested_output = bni()
        .args(["eval", "--format", "json", nested])
        .output()
        .expect("eval nested declaration");
    let nested_envelope: serde_json::Value =
        serde_json::from_slice(&nested_output.stdout).expect("one JSON envelope");
    assert!(
        nested_envelope["diagnostics"]
            .as_array()
            .is_some_and(|items| items
                .iter()
                .all(|item| item["code"] != "EVAL_START_PROMOTED"))
    );
}

#[test]
fn eval_does_not_promote_start_text_inside_string_or_comment() {
    let source = "// FUNCTION Start() AS VOID\nPRINT \"FUNCTION Start() AS VOID\"\n";
    let output = bni()
        .args(["eval", "--format", "json", source])
        .output()
        .expect("eval text containing Start");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["stdout"], "FUNCTION Start() AS VOID\n");
    assert_eq!(envelope["diagnostics"].as_array().map(Vec::len), Some(0));
}

#[test]
fn check_valid_program_exits_zero() {
    let status = bni()
        .args(["check", "examples/hello.bn"])
        .status()
        .expect("run bn check");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn eval_rejects_imports_after_the_leading_import_block() {
    let output = bni()
        .args([
            "eval",
            "--format",
            "json",
            "PRINT 1\nIMPORT HOST.Clock AS C\nPRINT 2",
        ])
        .output()
        .expect("run eval with late import");
    assert_eq!(output.status.code(), Some(1));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["diagnostics"][0]["code"], "E0100");
    assert_eq!(envelope["diagnostics"][0]["labels"][0]["start"]["line"], 2);
    assert_eq!(
        envelope["diagnostics"][0]["labels"][0]["start"]["offset"],
        8
    );
}

#[test]
fn eval_allows_leading_block_comments_before_imports() {
    for source in [
        "/* heading */\nIMPORT HOST.Clock AS C\nPRINT 1",
        "/* heading\ncontinued */\nIMPORT HOST.Clock AS C\nPRINT 1",
        "/* heading */ IMPORT HOST.Clock AS C\nPRINT 1",
        "/* heading\n*/ IMPORT HOST.Clock AS C\nPRINT 1",
    ] {
        let output = bni()
            .args(["eval", "--format", "json", source])
            .output()
            .expect("run eval with leading block comment");
        assert_eq!(output.status.code(), Some(0));
        let envelope: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("one JSON envelope");
        assert_eq!(envelope["stdout"], "1\n");
    }
}

#[test]
fn eval_stdin_source_is_consumed_before_runtime_input() {
    let mut child = bni()
        .args(["eval", "--stdin", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn eval stdin");
    child
        .stdin
        .take()
        .expect("stdin pipe")
        .write_all(
            b"LET value AS STRING OR EOF = INPUT()\nIF value IS EOF THEN\n PRINT \"EOF\"\nEND IF\n",
        )
        .expect("write source");
    let output = child.wait_with_output().expect("wait eval stdin");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["stdout"], "EOF\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn eval_preserves_host_args_after_separator() {
    let output = bni()
        .args([
            "eval",
            "--format",
            "json",
            "PRINT HOST.Args[1]",
            "--",
            "payload",
        ])
        .output()
        .expect("run eval with program arguments");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(envelope["stdout"], "payload\n");
}

#[test]
fn eval_warning_policy_controls_promotion_execution() {
    let source = "FUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n";
    let denied = bni()
        .args([
            "eval",
            "--format",
            "json",
            "--deny",
            "EVAL_START_PROMOTED",
            source,
        ])
        .output()
        .expect("deny promotion");
    assert_eq!(denied.status.code(), Some(1));
    let denied_envelope: serde_json::Value =
        serde_json::from_slice(&denied.stdout).expect("one JSON envelope");
    assert_eq!(denied_envelope["stdout"], "");
    assert_eq!(denied_envelope["diagnostics"][0]["severity"], "error");

    let allowed = bni()
        .args([
            "eval",
            "--format",
            "json",
            "--allow",
            "EVAL_START_PROMOTED",
            source,
        ])
        .output()
        .expect("allow promotion");
    assert_eq!(allowed.status.code(), Some(0));
    let allowed_envelope: serde_json::Value =
        serde_json::from_slice(&allowed.stdout).expect("one JSON envelope");
    assert_eq!(
        allowed_envelope["diagnostics"].as_array().map(Vec::len),
        Some(0)
    );
}

#[test]
fn eval_rejects_conflicting_source_forms_in_json() {
    for args in [
        vec!["eval", "--format", "json"],
        vec!["eval", "--format", "json", "--stdin", "PRINT 1"],
        vec!["eval", "--format", "json", "--session", "PRINT 1"],
    ] {
        let output = bni().args(args).output().expect("run invalid eval form");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stderr.is_empty());
        let envelope: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("one JSON envelope");
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["diagnostics"][0]["code"], "CONFIG_INVALID");
    }
}

#[test]
fn eval_supports_scalar_values_and_stop_status_without_protocol_leakage() {
    for source in ["PRINT TRUE", "PRINT \"á\"", "PRINT [1,2,3]"] {
        let output = bni()
            .args(["eval", "--format", "json", source])
            .output()
            .expect("eval scalar");
        assert_eq!(output.status.code(), Some(0));
        let envelope: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("one JSON envelope");
        assert!(
            envelope["stdout"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
        assert!(output.stderr.is_empty());
    }
    let stopped = bni()
        .args(["eval", "--format", "json", "PRINT 1\nPRINT 2\nSTOP 7"])
        .output()
        .expect("eval stop");
    assert_eq!(stopped.status.code(), Some(7));
    let envelope: serde_json::Value =
        serde_json::from_slice(&stopped.stdout).expect("one JSON envelope");
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["stdout"], "1\n2\n");
}

#[test]
fn eval_preserves_partial_output_before_an_unhandled_runtime_error() {
    let output = bni()
        .args(["eval", "--format", "json", "PRINT 1\nPRINT 1 DIV 0"])
        .output()
        .expect("eval runtime failure");
    assert_eq!(output.status.code(), Some(1));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("JSON envelope");
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["stdout"], "1\n");
    assert_eq!(envelope["diagnostics"][0]["code"], "DIVISION_BY_ZERO");
    assert!(output.stderr.is_empty());
}

#[test]
fn eval_treats_a_source_starting_with_dash_as_source_text() {
    let output = bni()
        .args(["eval", "--format", "json", "-1"])
        .output()
        .expect("eval negative expression");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("JSON envelope");
    assert_eq!(envelope["stdout"], "-1\n");
}

#[test]
fn eval_reports_unknown_import_and_import_cycle_with_stable_codes() {
    let missing = bni()
        .args(["eval", "--format", "json", "IMPORT Missing AS M\nPRINT 1"])
        .output()
        .expect("unknown import");
    assert_eq!(missing.status.code(), Some(1));
    let missing_json: serde_json::Value =
        serde_json::from_slice(&missing.stdout).expect("JSON envelope");
    assert_eq!(missing_json["diagnostics"][0]["code"], "MODULE_NOT_FOUND");

    let root = std::env::temp_dir().join(format!("bn-eval-cycle-{}", std::process::id()));
    fs::create_dir_all(&root).expect("cycle directory");
    fs::write(root.join("A.bn"), "IMPORT B AS B\n").expect("module A");
    fs::write(root.join("B.bn"), "IMPORT A AS A\n").expect("module B");
    let entry = root.join("main.bn");
    fs::write(
        &entry,
        "IMPORT A AS A\nFUNCTION Start() AS VOID\nEND FUNCTION\n",
    )
    .expect("cycle entry");
    let cycle = bni()
        .args(["run", entry.to_str().expect("entry path")])
        .output()
        .expect("import cycle");
    assert_eq!(cycle.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cycle.stderr).contains("IMPORT_CYCLE"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn eval_json_preserves_crlf_diagnostic_coordinates() {
    let mut child = bni()
        .args(["eval", "--stdin", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn CRLF eval");
    child
        .stdin
        .take()
        .expect("stdin pipe")
        .write_all(b"PRINT @\r\nPRINT 2\r\n")
        .expect("write CRLF source");
    let output = child.wait_with_output().expect("wait CRLF eval");
    assert_eq!(output.status.code(), Some(1));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    let label = &envelope["diagnostics"][0]["labels"][0];
    assert_eq!(label["start"]["line"], 1);
    assert_eq!(label["start"]["offset"], 6);
    assert!(output.stderr.is_empty());
}

#[test]
fn selected_config_applies_relative_diagnostic_overlay() {
    let root = std::env::temp_dir().join(format!("bn-diag-cli-{}", std::process::id()));
    let messages = root.join("messages");
    fs::create_dir_all(&messages).expect("diagnostic overlay directory");
    fs::write(
        root.join("config.toml"),
        "[diagnostics]\ndir = \"messages\"\n",
    )
    .expect("diagnostic config");
    fs::write(
        messages.join("parse.ftl"),
        "parse-error = Expected {$expected} in {$context}.\n    .title = Custom syntax title\n    .code = E0100\n",
    )
    .expect("diagnostic overlay");
    let output = bni()
        .args([
            "check",
            "--config",
            root.join("config.toml").to_str().expect("config path"),
            // An E0100 case; the overlay keeps the pre-0.6.2 template with
            // {$context}, which the schema still accepts.
            "tests/grammar/invalid/top-level-assignment.bn",
        ])
        .output()
        .expect("check with overlay");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Custom syntax title"));
    fs::remove_dir_all(root).expect("remove diagnostic fixture");
}

#[test]
fn malformed_diagnostic_overlay_is_an_eager_stable_tool_error() {
    let root = std::env::temp_dir().join(format!("bn-diag-invalid-{}", std::process::id()));
    let messages = root.join("messages");
    fs::create_dir_all(&messages).expect("diagnostic overlay directory");
    fs::write(
        root.join("config.toml"),
        "[diagnostics]\ndir = \"messages\"\n",
    )
    .expect("diagnostic config");
    fs::write(messages.join("parse.ftl"), "not valid Fluent\n")
        .expect("invalid diagnostic overlay");
    let output = bni()
        .args([
            "check",
            "--config",
            root.join("config.toml").to_str().expect("config path"),
            "examples/hello.bn",
        ])
        .output()
        .expect("check with invalid overlay");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("error[CONFIG_INVALID]"));
    assert!(stderr.contains("cannot load diagnostic catalog"));
    fs::remove_dir_all(root).expect("remove invalid diagnostic fixture");
}

#[test]
fn missing_diagnostic_overlay_is_an_eager_stable_tool_error() {
    let root = std::env::temp_dir().join(format!("bn-diag-missing-{}", std::process::id()));
    fs::create_dir_all(&root).expect("diagnostic config directory");
    fs::write(
        root.join("config.toml"),
        "[diagnostics]\ndir = \"missing\"\n",
    )
    .expect("diagnostic config");
    let output = bni()
        .args([
            "check",
            "--config",
            root.join("config.toml").to_str().expect("config path"),
            "examples/hello.bn",
        ])
        .output()
        .expect("check with missing overlay");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error[CONFIG_INVALID]"));
    fs::remove_dir_all(root).expect("remove missing diagnostic fixture");
}

#[test]
fn check_accepts_rpn_member_vector_assignment() {
    let output = bni()
        .args(["check", "examples/rpn-calculator.bn"])
        .output()
        .expect("check RPN calculator");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_accepts_nullable_returns_in_linear_collections() {
    let output = bni()
        .args(["check", "examples/linear_collections.bn"])
        .output()
        .expect("check linear collections");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_accepts_scalar_float_initializer_in_div_example() {
    let output = bni()
        .args(["check", "examples/div.bn"])
        .output()
        .expect("check division example");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_accepts_dispatch_task_returning_void() {
    let output = bni()
        .args(["check", "examples/parallel_work.bn"])
        .output()
        .expect("check parallel work example");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `file:` URI of an absolute path with forward slashes (RFC 8089); the
/// fixture paths need no percent-encoding.
fn file_uri(path: &std::path::Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("file://{slash}{path}")
}

#[test]
fn check_and_lsp_report_the_same_multi_file_diagnostic_owner() {
    let directory = TestDirectory::new("bn-cli-lsp-parity");
    let main_path = directory.join("main.bn");
    let module_path = directory.join("Module.bn");
    let main_text = "IMPORT Module AS Module\nFUNCTION Start() AS INTEGER\nRETURN Module.Value()\nEND FUNCTION\n";
    let module_text = "EXPORT FUNCTION Value() AS INTEGER\nRETURN \"bad\"\nEND FUNCTION\n";
    fs::write(&main_path, main_text).expect("write main parity fixture");
    fs::write(&module_path, module_text).expect("write module parity fixture");

    let cli = bni()
        .args(["check", main_path.to_str().expect("main path")])
        .output()
        .expect("run CLI parity check");
    assert_eq!(cli.status.code(), Some(1));
    let cli_stderr = String::from_utf8_lossy(&cli.stderr);
    assert!(cli_stderr.contains("TYPE_MISMATCH"));
    assert!(cli_stderr.contains("Module.bn:2"), "{cli_stderr}");

    // As an editor sends them: `file:///C:/…` on Windows, not `file://C:\…`.
    let main_uri = file_uri(&main_path);
    let module_uri = file_uri(&module_path);
    let documents = HashMap::from([
        (
            main_uri.clone(),
            bn_source::SourceFile::new(main_uri, main_text),
        ),
        (
            module_uri.clone(),
            bn_source::SourceFile::new(module_uri.clone(), module_text),
        ),
    ]);
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let diagnostics = bn_lsp::diagnostics_for_documents(&main_path, &documents, &mut session);
    let module_diagnostics = diagnostics.get(&module_uri).expect("module diagnostics");
    assert_eq!(module_diagnostics.len(), 1);
    assert_eq!(
        module_diagnostics[0].code,
        Some(lsp_types::NumberOrString::String("TYPE_MISMATCH".into()))
    );
    assert_eq!(module_diagnostics[0].range.start.line, 1);
    assert_eq!(module_diagnostics[0].range.start.character, 7);
}

#[test]
fn warning_policy_controls_unreachable_diagnostic_end_to_end() {
    let default = bni()
        .args(["check", "tests/grammar/valid/unreachable-warning.bn"])
        .output()
        .expect("run default warning check");
    assert_eq!(default.status.code(), Some(0));
    let default_stderr = String::from_utf8_lossy(&default.stderr);
    assert!(default_stderr.contains("warning[UNREACHABLE_CODE]"));

    let allowed = bni()
        .args([
            "check",
            "--allow",
            "UNREACHABLE_CODE",
            "tests/grammar/valid/unreachable-warning.bn",
        ])
        .output()
        .expect("run allowed warning check");
    assert_eq!(allowed.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&allowed.stderr).contains("UNREACHABLE_CODE"));

    let denied = bni()
        .args([
            "check",
            "--deny",
            "UNREACHABLE_CODE",
            "tests/grammar/valid/unreachable-warning.bn",
        ])
        .output()
        .expect("run denied warning check");
    assert_eq!(denied.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&denied.stderr).contains("error[UNREACHABLE_CODE]"));
}

#[test]
fn warning_flags_cannot_demote_hard_type_errors() {
    let path = std::env::temp_dir().join(format!(
        "basicnext-hard-error-policy-{}.bn",
        std::process::id()
    ));
    fs::write(
        &path,
        "FUNCTION Start() AS VOID\nDIM value AS INTEGER\nvalue = \"bad\"\nEND FUNCTION\n",
    )
    .expect("write hard-error fixture");
    let output = bni()
        .args(["check", "--allow", "TYPE_MISMATCH"])
        .arg(&path)
        .output()
        .expect("run hard-error warning policy check");
    let _ = fs::remove_file(&path);
    assert_ne!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stderr).contains("TYPE_MISMATCH"));
}

#[test]
fn cli_warning_policy_overrides_config_per_code() {
    let config_path = std::env::temp_dir().join(format!(
        "basicnext-warning-policy-{}.toml",
        std::process::id()
    ));
    fs::write(
        &config_path,
        "[warnings]\ndefault = \"warn\"\n[warnings.levels]\nUNUSED_BINDING = \"error\"\n",
    )
    .expect("write warning policy config");

    let config_deny = bni()
        .args([
            "check",
            "--config",
            config_path.to_str().expect("config path"),
            "tests/grammar/valid/unused-binding-warning.bn",
        ])
        .output()
        .expect("run config warning policy");
    assert_eq!(
        config_deny.status.code(),
        Some(1),
        "stderr: {}",
        String::from_utf8_lossy(&config_deny.stderr)
    );
    assert!(String::from_utf8_lossy(&config_deny.stderr).contains("error[UNUSED_BINDING]"));

    let cli_allow = bni()
        .args([
            "check",
            "--config",
            config_path.to_str().expect("config path"),
            "--allow",
            "UNUSED_BINDING",
            "tests/grammar/valid/unused-binding-warning.bn",
        ])
        .output()
        .expect("run CLI-overridden warning policy");
    let _ = fs::remove_file(&config_path);
    assert_eq!(cli_allow.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&cli_allow.stderr).contains("UNUSED_BINDING"));
}

#[test]
fn warning_analysis_emits_unused_binding() {
    let output = bni()
        .args(["check", "tests/grammar/valid/unused-binding-warning.bn"])
        .output()
        .expect("run unused binding check");
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stderr).contains("warning[UNUSED_BINDING]"));
}

#[test]
fn warning_analysis_exempts_public_exported_class_bindings() {
    for example in ["examples/clock.bn", "examples/global.bn"] {
        let output = bni()
            .args(["check", example])
            .output()
            .expect("run example check");
        assert_eq!(output.status.code(), Some(0));
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("warning[UNUSED_BINDING]"),
            "{example}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn warning_analysis_emits_unused_import() {
    let output = bni()
        .args(["check", "tests/grammar/valid/unused-import-warning.bn"])
        .output()
        .expect("run unused import check");
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stderr).contains("warning[UNUSED_IMPORT]"));
}

/// An import used only in types is used: qualified (`NEW FS.File()`,
/// `AS Net.Address`, `AS Json.Json`), an imported class by its alias
/// (`IMPORT Shapes.Circle AS C` … `AS C = NEW C()`), or a capability `BNLog`
/// writes through (removing it breaks `AddFile` / `AddConsole`).
#[test]
fn imports_used_only_in_types_are_not_reported_unused() {
    for path in [
        "tests/grammar/valid/import-used-in-types.bn",
        "tests/grammar/valid/import-granted-to-bnlog.bn",
        "tests/modules/qualified-export/main.bn",
    ] {
        let output = bni()
            .args(["check", path])
            .output()
            .expect("run import check");
        assert_eq!(output.status.code(), Some(0), "{path}");
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("UNUSED_IMPORT"),
            "{path}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn check_network_client_server_examples_exit_zero() {
    let status = bni()
        .args(["check", "examples/socket.bn"])
        .status()
        .expect("run bn check");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn check_icmp_ping_example_exits_zero() {
    let status = bni()
        .args(["check", "examples/icmp-ping.bn"])
        .status()
        .expect("check ICMP ping example");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn scramble_example_checks_clean_and_demo_exits_zero() {
    let check = bni()
        .args(["check", "examples/bn_scramble.bn"])
        .output()
        .expect("check scramble example");
    assert_eq!(check.status.code(), Some(0));
    let check_err = String::from_utf8_lossy(&check.stderr);
    assert!(check_err.is_empty(), "scramble check stderr: {check_err}");

    let demo = bni()
        .args([
            "run",
            "examples/bn_scramble.bn",
            "--",
            "--demo",
            "--frames",
            "32",
            "--quiet",
        ])
        .output()
        .expect("run scramble demo");
    assert_eq!(demo.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&demo.stdout),
        "SCRAMBLE DEMO frames=32 score=230 ships=4 fuel=83 status=RUN result=OK\n"
    );
    let demo_err = String::from_utf8_lossy(&demo.stderr);
    assert!(demo_err.is_empty(), "scramble demo stderr: {demo_err}");

    let shown = bni()
        .args([
            "run",
            "examples/bn_scramble.bn",
            "--",
            "--demo",
            "--frames",
            "8",
        ])
        .output()
        .expect("run scramble demo frames");
    assert_eq!(shown.status.code(), Some(0));
    let board = String::from_utf8_lossy(&shown.stdout);
    assert!(
        board.contains("....>"),
        "playfield missing the ship: {board}"
    );
    assert!(
        board.contains("FUEL ["),
        "playfield missing the fuel gauge: {board}"
    );
    assert!(
        board.contains("Z1 MISSILES"),
        "playfield missing the missile zone: {board}"
    );
    assert!(
        board.contains("result=OK"),
        "shown demo missing result: {board}"
    );
}

#[test]
fn socket_example_help_exits_zero() {
    let output = bni()
        .args(["run", "examples/socket.bn", "--", "--help"])
        .output()
        .expect("run socket example help");
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage:"));
}

#[test]
fn socket_examples_exchange_tcp_and_udp_messages() {
    for protocol in ["--tcp", "--udp"] {
        for family in [None, Some("--ipv6")] {
            // `{family:?}` would put quotes in the name, invalid on Windows. The
            // log and the port are this run's own: two suites running at once
            // (two gates) shared the example's fixed ports and log names.
            let log = std::env::temp_dir()
                .join(format!(
                    "basicnext-socket{protocol}{}-{}.jsonl",
                    family.unwrap_or("--ipv4"),
                    std::process::id()
                ))
                .display()
                .to_string();
            let loopback = if family.is_some() {
                "[::1]:0"
            } else {
                "127.0.0.1:0"
            };
            let port = if protocol == "--tcp" {
                std::net::TcpListener::bind(loopback).map(|probe| probe.local_addr())
            } else {
                std::net::UdpSocket::bind(loopback).map(|probe| probe.local_addr())
            };
            let port = match port.and_then(|address| address) {
                Ok(address) => address.port().to_string(),
                // A sandbox without network permission (as the server check
                // below); any other failure is a failure.
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
                Err(error) => panic!("probe a free {protocol} port on {loopback}: {error}"),
            };
            let _ = fs::remove_file(&log);
            let mut server_command = bni();
            server_command.args([
                "run",
                "examples/socket.bn",
                "--",
                protocol,
                "--server",
                "--log",
                &log,
                "--port",
                &port,
            ]);
            let mut client_command = bni();
            client_command.args([
                "run",
                "examples/socket.bn",
                "--",
                protocol,
                "--client",
                "--port",
                &port,
            ]);
            if let Some(family) = family {
                server_command.arg(family);
                client_command.arg(family);
            }
            let mut server_process = server_command
                .stdout(Stdio::piped())
                .spawn()
                .expect("start server example");
            // The server prints "listening" once bound; a fixed sleep raced
            // a slow start and the client was refused.
            let mut server_stdout =
                std::io::BufReader::new(server_process.stdout.take().expect("server stdout"));
            let mut first_line = String::new();
            server_stdout
                .read_line(&mut first_line)
                .expect("read server status");
            // The server binds first: anything but "listening" (a port in use
            // exits with 3) is its failure, and the client must not run
            // against whatever else holds the port.
            if first_line.trim() != "listening" {
                let mut rest = String::new();
                let _ = server_stdout.read_to_string(&mut rest);
                let status = server_process.wait().expect("wait for server example");
                let output = first_line + &rest;
                if output.contains("Operation not permitted") {
                    return;
                }
                panic!("server did not listen ({status}): {output}");
            }
            let client = client_command.output().expect("run client example");
            let mut rest = String::new();
            server_stdout
                .read_to_string(&mut rest)
                .expect("read server output");
            let status = server_process.wait().expect("wait for server example");
            let server = std::process::Output {
                status,
                stdout: (first_line + &rest).into_bytes(),
                stderr: Vec::new(),
            };
            if String::from_utf8_lossy(&server.stdout).contains("Operation not permitted") {
                let _ = fs::remove_file(&log);
                return;
            }
            assert_eq!(
                client.status.code(),
                Some(0),
                "client={client:?}; server={server:?}"
            );
            assert_eq!(server.status.code(), Some(0), "server={server:?}");
            assert!(String::from_utf8_lossy(&client.stdout).contains("reply verified"));
            assert!(String::from_utf8_lossy(&server.stdout).contains("request accepted"));
            let log_contents = fs::read_to_string(&log).expect("server connection log");
            assert!(log_contents.contains("connection accepted"));
            let _ = fs::remove_file(log);
        }
    }
}

#[test]
fn language_error_exits_one() {
    let status = bni()
        .args(["check", "tests/grammar/invalid/untyped-let.bn"])
        .status()
        .expect("run bn check");
    assert_eq!(status.code(), Some(1));
}

#[test]
fn missing_source_exits_two() {
    let status = bni()
        .args(["check", "no-such-file.bn"])
        .status()
        .expect("run bn check");
    assert_eq!(status.code(), Some(2));
}

#[test]
fn unknown_option_exits_two() {
    let status = bni()
        .args(["check", "--nope", "examples/hello.bn"])
        .status()
        .expect("run bn check");
    assert_eq!(status.code(), Some(2));
}

/// 4.4 — `bn eval` runs a HOST.Exec program and captures the child's stdout in
/// the JSON envelope's program-stdout field. The captured stream must not leak
/// onto the process channels or corrupt the single JSON object (D-T1-03).
#[test]
fn eval_host_exec_produces_structured_json_without_channel_corruption() {
    let base = std::env::temp_dir().join(format!("basicnext-eval-exec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create eval exec dir");
    let helper = compile_exec_helper(&base);
    let helper_bn = helper.to_string_lossy().replace('\\', "\\\\");
    let program = format!(
        "IMPORT HOST.Exec AS Exec\nFUNCTION Start() AS VOID\nLET r AS Exec.Result OR Error = Exec.Run(\"{helper_bn}\", [\"stdout\", \"hi-from-child\"])\nIF r IS Error THEN\nPRINT \"error\", r.Code\nELSE\nPRINT r.Stdout\nEND IF\nEND FUNCTION\n"
    );
    // Explicit program mode: no promotion warning (D-T1-02), so the envelope's
    // diagnostics stay empty and the test isolates the exec-capture concern.
    let output = bni()
        .args(["eval", "--format", "json", "--mode", "program", &program])
        .output()
        .expect("run bn eval HOST.Exec");
    assert_eq!(output.status.code(), Some(0));
    assert!(
        output.stderr.is_empty(),
        "process stderr leaked: {:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("exactly one JSON envelope");
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["exit_code"], 0);
    assert_eq!(envelope["stdout"], "hi-from-child\n");
    assert_eq!(envelope["diagnostics"].as_array().map(Vec::len), Some(0));
    let _ = fs::remove_dir_all(&base);
}

/// 4.4 — a restricted profile denies HOST.Exec in eval exactly as in `bni run`
/// and native artifacts: the call returns Error 11 and the child side-effect
/// marker is never produced (GC-POL: denial is observed, not just reported).
#[test]
fn eval_host_exec_restricted_profile_denies_execution_and_side_effect() {
    let base = std::env::temp_dir().join(format!("basicnext-eval-deny-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create eval deny dir");
    let helper = compile_exec_helper(&base);
    let helper_bn = helper.to_string_lossy().replace('\\', "\\\\");
    let marker = base.join("marker");
    let marker_bn = marker.to_string_lossy().replace('\\', "\\\\");
    let program = format!(
        "IMPORT HOST.Exec AS Exec\nFUNCTION Start() AS VOID\nLET r AS Exec.Result OR Error = Exec.Run(\"{helper_bn}\", [\"touch\", \"{marker_bn}\"])\nIF r IS Error THEN\nPRINT \"denied\", r.Code\nELSE\nPRINT \"ran\", r.ReturnCode\nEND IF\nEND FUNCTION\n"
    );
    let config = base.join("deny.toml");
    fs::write(&config, "[host.exec]\nmode = \"deny\"\n").expect("write exec policy");
    let output = bni()
        .args(["eval", "--format", "json", &program])
        .env("BN_HOST_CONFIG", &config)
        .output()
        .expect("run bn eval denied HOST.Exec");
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("exactly one JSON envelope");
    assert_eq!(envelope["stdout"], "denied 11\n");
    assert!(
        !marker.exists(),
        "denied HOST.Exec must not spawn the child or create its side-effect marker"
    );
    let _ = fs::remove_dir_all(&base);
}

/// The ceiling follows use, not the import (0.7.md, "Host capabilities"):
/// an `IMPORT HOST.FileSystem` nothing reads runs under `--no-filesystem`.
#[test]
fn run_without_filesystem_accepts_an_unused_import() {
    let output = bni()
        .args([
            "run",
            "--no-filesystem",
            "tests/grammar/valid/filesystem-import-only.bn",
        ])
        .output()
        .expect("run import-only FileSystem without capability");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("ran"));
}

/// `bni run` honours `host.exec.capture_limit_bytes` and
/// `host.exec.timeout_ms` with the same observables as the native E10b/E14
/// fixtures: one policy parser on both backends.
#[test]
fn interpreter_honours_exec_ceiling_config_like_native() {
    let base = std::env::temp_dir().join(format!(
        "basicnext-interp-exec-policy-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create directory");
    let helper = compile_exec_helper(&base);
    let helper_bn = helper.to_string_lossy().replace('\\', "\\\\");
    let limited = base.join("limited.bn");
    fs::write(
        &limited,
        format!(
            "IMPORT HOST.Exec AS Exec\nFUNCTION Start() AS VOID\nLET r AS Exec.Result OR Error = Exec.Run(\"{helper_bn}\", [\"stdout-bytes\", \"4096\"])\nIF r IS Error THEN\nPRINT \"limit\", r.Code\nELSE\nPRINT \"unexpected\", LEN(r.Stdout)\nEND IF\nEND FUNCTION\n"
        ),
    )
    .expect("write limited program");
    let config = base.join("exec.toml");
    fs::write(&config, "[host.exec]\ncapture_limit_bytes = 1024\n")
        .expect("write exec capture limit");
    let run = bni()
        .args(["run"])
        .arg(&limited)
        .env("BN_HOST_CONFIG", &config)
        .output()
        .expect("run limited program");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "limit 8\n");

    let slow = base.join("slow.bn");
    fs::write(
        &slow,
        format!(
            "IMPORT HOST.Exec AS Exec\nFUNCTION Start() AS VOID\nLET r AS Exec.Result OR Error = Exec.Run(\"{helper_bn}\", [\"block\"])\nIF r IS Error THEN\nPRINT \"timeout\", r.Code\nELSE\nPRINT \"unexpected\", r.ReturnCode\nEND IF\nEND FUNCTION\n"
        ),
    )
    .expect("write slow program");
    fs::write(&config, "[host.exec]\ntimeout_ms = 200\n").expect("write exec timeout");
    let run = bni()
        .args(["run"])
        .arg(&slow)
        .env("BN_HOST_CONFIG", &config)
        .output()
        .expect("run slow program");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "timeout 9\n");
    let _ = fs::remove_dir_all(&base);
}

/// A syntax error says what was expected once, and a rule violation is
/// its own identity (E0101), both with cause and help.
#[test]
fn syntax_errors_state_the_expectation_or_the_rule() {
    let output = bni()
        .args(["check", "tests/grammar/invalid/top-level-assignment.bn"])
        .output()
        .expect("run check");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error[E0100]: Syntax error: Expected IMPORT or a top-level declaration."),
        "{stderr}"
    );
    assert!(!stderr.contains("Expected expected"), "{stderr}");
    assert!(
        stderr.contains("= cause:") && stderr.contains("= help:"),
        "{stderr}"
    );
}

/// `NAME_NOT_FOUND` carries the name and the place it was looked up as
/// separate facts.
#[test]
fn unknown_member_names_the_member_and_its_owner() {
    let output = bni()
        .args(["check", "tests/grammar/invalid/unknown-host-member.bn"])
        .output()
        .expect("run check");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(
            "error[NAME_NOT_FOUND]: Undefined name: Name 'CLS' was not found in the members of type 'HOST.Console'."
        ),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const CORE_NATIVE_1_PACK: &str = "\
EXPORT CLASS Item
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(id AS INTEGER)
        SELF.id = id
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"drop\", SELF.id
    END FUNCTION
END CLASS
EXPORT STRUCT Pack
    item AS Item OR NULL = NULL
    nums AS INTEGER[2] = [1, 2]
END STRUCT
EXPORT FUNCTION MakePack() AS Pack OR Error
    LET p AS Pack
    p.item = NEW Item(7)
    p.nums[0] = 10
    RETURN p
END FUNCTION
";

const CORE_NATIVE_1_MAIN: &str = "\
IMPORT pack AS P
FUNCTION Start() AS VOID
    LET res AS P.Pack OR Error = P.MakePack()
    IF res IS P.Pack THEN
        PRINT res.nums[0]
    END IF
END FUNCTION
";

#[test]
fn core_native_1_boxed_struct_alternative_releases_nested_ownership_and_checks_alloc() {
    let base = std::env::temp_dir().join(format!("basicnext-core-native-1-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create directory");
    fs::write(base.join("pack.bn"), CORE_NATIVE_1_PACK).expect("write helper module");
    let program = base.join("boxed_struct.bn");
    fs::write(&program, CORE_NATIVE_1_MAIN).expect("write program");

    let interp = bni().args(["run"]).arg(&program).output().expect("run bni");
    assert_eq!(
        interp.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interp.stdout), "10\ndrop 7\n");

    let bnc_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_bni"))
        .parent()
        .expect("target dir")
        .join(format!("bnc{}", std::env::consts::EXE_SUFFIX));
    let llvm_path = base.join("boxed_struct.ll");
    let emit = Command::new(&bnc_bin)
        .args(["--emit", "llvm-ir", "-o"])
        .arg(&llvm_path)
        .arg(&program)
        .output()
        .expect("emit llvm-ir");
    assert_eq!(
        emit.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let llvm = fs::read_to_string(&llvm_path).expect("read llvm ir");
    assert!(
        llvm.contains("bn_rt_alloc_checked"),
        "expected checked allocation in boxed struct/copy witness:\n{llvm}"
    );
    assert!(
        llvm.contains("bn_rt_boxed_release"),
        "expected checked boxed release in LLVM IR"
    );
    assert!(
        llvm.contains("__bn_destroy_storage_"),
        "expected storage destroy witness for boxed struct cleanup"
    );

    for (label, extra) in [
        ("native static", Vec::<&str>::new()),
        ("native dynamic", vec!["--dynamic-libraries"]),
    ] {
        let exe = base.join(format!(
            "{}{}",
            label.replace(' ', "_"),
            std::env::consts::EXE_SUFFIX
        ));
        let mut cmd = Command::new(&bnc_bin);
        cmd.args(&extra).arg(&program).arg("-o").arg(&exe);
        let built = cmd.output().expect("compile native");
        assert_eq!(
            built.status.code(),
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ran = Command::new(&exe).output().expect("run native");
        assert_eq!(
            ran.status.code(),
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "10\ndrop 7\n",
            "{label}"
        );
    }

    let _ = fs::remove_dir_all(&base);
}

const CORE_VERIFY_1_PROGRAM: &str = "\
CLASS Node
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(id AS INTEGER)
        SELF.id = id
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"drop\", SELF.id
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET n AS Node = NEW Node(42)
    LET w AS WEAK Node OR NULL = n
    PRINT w IS NULL
    RELEASE n
    PRINT w IS NULL
END FUNCTION
";

#[test]
fn core_verify_1_runtime_ownership_and_exit_verification_agree_across_backends() {
    let base = std::env::temp_dir().join(format!("basicnext-core-verify-1-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create directory");
    let program = base.join("verify_arc.bn");
    fs::write(&program, CORE_VERIFY_1_PROGRAM).expect("write program");

    let interp = bni().args(["run"]).arg(&program).output().expect("run bni");
    assert_eq!(
        interp.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&interp.stdout),
        "FALSE\ndrop 42\nTRUE\n"
    );

    let bnc_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_bni"))
        .parent()
        .expect("target dir")
        .join(format!("bnc{}", std::env::consts::EXE_SUFFIX));
    for (label, extra) in [
        ("native static", Vec::<&str>::new()),
        ("native dynamic", vec!["--dynamic-libraries"]),
    ] {
        let exe = base.join(format!(
            "{}{}",
            label.replace(' ', "_"),
            std::env::consts::EXE_SUFFIX
        ));
        let built = Command::new(&bnc_bin)
            .args(&extra)
            .arg(&program)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("compile native");
        assert_eq!(
            built.status.code(),
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ran = Command::new(&exe)
            .env("BN_ARC_VERIFY", "1")
            .output()
            .expect("run native with BN_ARC_VERIFY=1");
        assert_eq!(
            ran.status.code(),
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "FALSE\ndrop 42\nTRUE\n",
            "{label}"
        );
    }
    let _ = fs::remove_dir_all(&base);
}
