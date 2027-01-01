#![allow(clippy::map_unwrap_or)]

//! Integration tests of the `bni` executable surface.
//! The interpreter behaviour itself is covered by the relocated `tests/cli.rs`
//! suite (activity 2.4); here: command set, version, JSON channel purity and
//! the rejection of compiler-only flags.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use std::process::Command;

const WORKSPACE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn bni() -> Command {
    let path = std::env::var_os("BN_INTERPRETER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_bni")));
    let mut command = Command::new(path);
    command.current_dir(WORKSPACE);
    command
}

#[test]
fn bni_help_lists_only_interpreter_commands() {
    let output = bni().arg("--help").output().expect("run bni --help");
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    for command in ["eval", "check", "lex", "run", "lsp", "dap"] {
        assert!(
            help.contains(&format!("\n  {command} ")),
            "help missing {command}"
        );
    }
    assert!(!help.contains("\n  build "), "build belongs to bnc");
    assert!(!help.contains("--target"), "compiler flags belong to bnc");
    assert!(help.contains("--module-path"));
}

/// A server does not start without the policy it was asked for.
#[test]
fn a_server_refuses_a_config_option_that_selects_no_file() {
    for server in ["dap", "lsp"] {
        for options in [&["--config"][..], &["--config", "a", "--config", "b"]] {
            let output = bni()
                .arg(server)
                .args(options)
                .stdin(std::process::Stdio::null())
                .output()
                .expect("run bni");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{server} {options:?}");
            assert!(stderr.contains("--config"), "{server}: {stderr}");
            assert!(output.stdout.is_empty(), "{server} {options:?}");
        }
    }
}

#[test]
fn bni_version_matches_the_crate() {
    let output = bni().arg("--version").output().expect("run bni --version");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        concat!("bni ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn bni_runs_and_checks_programs() {
    let ran = bni()
        .args(["run", "tests/grammar/valid/print-integer.bn"])
        .output()
        .expect("run bni run");
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), "42");
    let checked = bni()
        .args(["check", "tests/grammar/valid/print-integer.bn"])
        .output()
        .expect("run bni check");
    assert!(checked.status.success());
    assert!(String::from_utf8_lossy(&checked.stdout).contains("checks passed"));
}

#[test]
fn bni_eval_json_owns_stdout_and_keeps_stderr_clean() {
    let output = bni()
        .args(["eval", "-vv", "--format", "json", "PRINT 1"])
        .output()
        .expect("run bni eval JSON");
    assert_eq!(output.status.code(), Some(0));
    assert!(
        output.stderr.is_empty(),
        "stderr must stay clean in JSON mode"
    );
    let envelope: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON document on stdout");
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(envelope["stdout"], "1\n");
}

#[test]
fn bni_rejects_compiler_only_flags_and_the_build_command() {
    let target = bni()
        .args([
            "run",
            "--target",
            "wasm32",
            "tests/grammar/valid/print-integer.bn",
        ])
        .output()
        .expect("run bni --target");
    assert_eq!(target.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&target.stderr).contains("unknown or repeated option '--target'")
    );
    let build = bni()
        .args(["build", "tests/grammar/valid/print-integer.bn"])
        .output()
        .expect("run bni build");
    assert_eq!(build.status.code(), Some(2));
    // `build` is not a bni command: the error comes with bni's own help.
    assert!(String::from_utf8_lossy(&build.stderr).contains("usage: bni"));
}

/// Frontend artifacts are a compiler surface (BDFL, 2026-10-07): `--emit` is a
/// `bnc` option, unknown to `bni`, which prints the error and its help.
#[test]
fn bni_refuses_emit_as_an_unknown_option() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/hello.bn");
    for command in ["check", "run", "lex"] {
        let output = bni()
            .args([command, "--emit", "ir", source])
            .output()
            .expect("run bni");
        assert_eq!(output.status.code(), Some(2), "{command}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("unknown or repeated option '--emit'"),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
