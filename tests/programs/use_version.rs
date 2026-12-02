// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `//use_version=X.Y.Z` directive parity across `bni check`, `bni run`,
//! `bnc`, and `bn_lsp` (0.7.md, "Language version directive (0.7.0)").

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use bn_frontend::frontend_session::FrontendSession;
use bn_lsp::diagnostics_for_documents;
use bn_source::SourceFile;

use super::support::{TestDir, bnc, bni, run};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

fn file_uri(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    let normalized = if cfg!(windows) {
        let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        format!("/{}", stripped.replace('\\', "/"))
    } else {
        raw.into_owned()
    };
    format!("file://{normalized}")
}

fn lsp_diagnostics(entry: &Path, files: &[(&Path, &str)]) -> HashMap<String, Vec<String>> {
    let mut documents = HashMap::new();
    for (path, text) in files {
        let uri = file_uri(path);
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        documents.insert(
            uri,
            SourceFile::new(canonical.display().to_string(), (*text).to_owned()),
        );
    }
    let mut session = FrontendSession::default();
    diagnostics_for_documents(entry, &documents, &mut session)
        .into_iter()
        .map(|(uri, diags)| {
            let codes = diags
                .into_iter()
                .map(|d| {
                    let sev = match d.severity {
                        Some(lsp_types::DiagnosticSeverity::WARNING) => "warning",
                        Some(lsp_types::DiagnosticSeverity::ERROR) => "error",
                        _ => "other",
                    };
                    let code = match d.code {
                        Some(lsp_types::NumberOrString::String(s)) => s,
                        Some(lsp_types::NumberOrString::Number(n)) => n.to_string(),
                        None => String::new(),
                    };
                    format!("{sev}[{code}]: {}", d.message)
                })
                .collect();
            (uri, codes)
        })
        .collect()
}

fn run_case(
    label: &str,
    main_source: &str,
    helper_source: Option<&str>,
    expected_exit: i32,
    expected_stdout: &str,
    expect_warning_in: Option<&str>,
) {
    let dir = TestDir::new(&format!("use-version-{label}")).expect("create test dir");
    let main_path = dir.join("main.bn");
    fs::write(&main_path, main_source).expect("write main.bn");
    let mut open_files: Vec<(std::path::PathBuf, &str)> = vec![(main_path.clone(), main_source)];
    if let Some(helper) = helper_source {
        let helper_path = dir.join("Helper.bn");
        fs::write(&helper_path, helper).expect("write Helper.bn");
        open_files.push((helper_path, helper));
    }

    // 1. bni check
    let check_out = run(
        bni().arg("check").arg(&main_path).current_dir(dir.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni check");
    let check_stderr = String::from_utf8_lossy(&check_out.stderr);
    assert!(
        check_out.status.success(),
        "{label}: bni check must not fail: {check_stderr}"
    );

    // 2. bni run
    let mut run_out = run(
        bni().arg("run").arg(&main_path).current_dir(dir.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni run");
    run_out.accept_expected_status();
    let run_stderr = String::from_utf8_lossy(&run_out.stderr);
    let run_stdout = String::from_utf8_lossy(&run_out.stdout);
    assert_eq!(
        run_out.status.code(),
        Some(expected_exit),
        "{label}: bni run exit status mismatch (stderr: {run_stderr})"
    );
    assert_eq!(run_stdout, expected_stdout, "{label}: bni run stdout");

    // 3. bnc compile + execute
    let binary = dir.join(format!("prog{}", std::env::consts::EXE_SUFFIX));
    let bnc_out = run(
        bnc()
            .arg(&main_path)
            .arg("-o")
            .arg(&binary)
            .current_dir(dir.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bnc");
    let bnc_stderr = String::from_utf8_lossy(&bnc_out.stderr);
    assert!(
        bnc_out.status.success(),
        "{label}: bnc must not fail: {bnc_stderr}"
    );
    let mut exec_out = run(
        Command::new(&binary).current_dir(dir.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled binary");
    exec_out.accept_expected_status();
    assert_eq!(
        exec_out.status.code(),
        Some(expected_exit),
        "{label}: bnc binary exit status mismatch"
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout),
        expected_stdout,
        "{label}: bnc binary stdout"
    );

    // 4. bn_lsp diagnostics
    let open_refs: Vec<(&Path, &str)> = open_files.iter().map(|(p, s)| (p.as_path(), *s)).collect();
    let lsp = lsp_diagnostics(&main_path, &open_refs);

    assert_use_version_warnings(
        label,
        &check_stderr,
        &run_stderr,
        &bnc_stderr,
        &lsp,
        expect_warning_in,
    );
}

fn assert_use_version_warnings(
    label: &str,
    check_stderr: &str,
    run_stderr: &str,
    bnc_stderr: &str,
    lsp: &HashMap<String, Vec<String>>,
    expect_warning_in: Option<&str>,
) {
    if let Some(expected_module) = expect_warning_in {
        for (tool, stderr) in [
            ("bni check", check_stderr),
            ("bni run", run_stderr),
            ("bnc", bnc_stderr),
        ] {
            assert!(
                stderr.contains("warning[LANGUAGE_VERSION]"),
                "{label} ({tool}): expected LANGUAGE_VERSION warning, got:\n{stderr}"
            );
            assert!(
                stderr.contains(expected_module),
                "{label} ({tool}): expected warning to name `{expected_module}`, got:\n{stderr}"
            );
        }
        assert_eq!(
            check_stderr, bnc_stderr,
            "{label}: bni check and bnc must emit the same warning"
        );
        assert_eq!(
            check_stderr, run_stderr,
            "{label}: bni check and bni run must emit the same warning"
        );
        let all_lsp: Vec<&String> = lsp.values().flat_map(|v| v.iter()).collect();
        assert!(
            all_lsp
                .iter()
                .any(|msg| msg.contains("warning[LANGUAGE_VERSION]")
                    && msg.contains(expected_module)),
            "{label} (bn_lsp): expected warning[LANGUAGE_VERSION] naming `{expected_module}`, got: {lsp:?}"
        );
        assert!(
            !all_lsp.iter().any(|msg| msg.starts_with("error[")),
            "{label} (bn_lsp): directive must never be an error, got: {lsp:?}"
        );
    } else {
        for (tool, stderr) in [
            ("bni check", check_stderr),
            ("bni run", run_stderr),
            ("bnc", bnc_stderr),
        ] {
            assert!(
                !stderr.contains("LANGUAGE_VERSION"),
                "{label} ({tool}): unexpected LANGUAGE_VERSION warning:\n{stderr}"
            );
        }
        let all_lsp: Vec<&String> = lsp.values().flat_map(|v| v.iter()).collect();
        assert!(
            !all_lsp.iter().any(|msg| msg.contains("LANGUAGE_VERSION")),
            "{label} (bn_lsp): unexpected LANGUAGE_VERSION warning: {lsp:?}"
        );
    }
}

pub(crate) fn run_use_version_directive_warns_alike() {
    // Older language line (0.6.0): warns identically, runs and exits 0.
    run_case(
        "older-line",
        "//use_version=0.6.0\nFUNCTION Start() AS VOID\n    PRINT \"ok\"\nEND FUNCTION\n",
        None,
        0,
        "ok\n",
        Some("main.bn"),
    );

    // Newer language line (0.8.0) with spaces after `//` and around `=`, non-zero STOP exit preserved.
    run_case(
        "newer-line-spaced",
        "// License header\n// use_version = 0.8.0\nFUNCTION Start() AS VOID\n    PRINT \"stop\"\n    STOP 7\nEND FUNCTION\n",
        None,
        7,
        "stop\n",
        Some("main.bn"),
    );

    // Malformed directives: warn identically, never error, preserve exit status.
    for (label, header) in [
        ("malformed-alpha", "//use_version=abc"),
        ("malformed-short", "// use_version = 0.7"),
        ("malformed-empty", "//use_version="),
    ] {
        run_case(
            label,
            &format!("{header}\nFUNCTION Start() AS VOID\n    PRINT \"mal\"\nEND FUNCTION\n"),
            None,
            0,
            "mal\n",
            Some("main.bn"),
        );
    }

    // Matching directives (exact and different patch), absent directive, and directive after code: no warning.
    for (label, src) in [
        (
            "matching-exact",
            "//use_version=0.7.0\nFUNCTION Start() AS VOID\n    PRINT \"m\"\nEND FUNCTION\n",
        ),
        (
            "matching-patch-spaced",
            "// use_version = 0.7.42\nFUNCTION Start() AS VOID\n    PRINT \"m\"\nEND FUNCTION\n",
        ),
        (
            "absent",
            "FUNCTION Start() AS VOID\n    PRINT \"m\"\nEND FUNCTION\n",
        ),
        (
            "after-code",
            "FUNCTION Start() AS VOID\n    //use_version=0.6.0\n    PRINT \"m\"\nEND FUNCTION\n",
        ),
    ] {
        run_case(label, src, None, 0, "m\n", None);
    }

    // Imported module with older version: warning names the imported module (`Helper.bn`).
    run_case(
        "imported-module",
        "//use_version=0.7.0\nIMPORT Helper AS H\nFUNCTION Start() AS VOID\n    PRINT H.Answer()\nEND FUNCTION\n",
        Some(
            "//use_version=0.6.0\nEXPORT FUNCTION Answer() AS INTEGER\n    RETURN 42\nEND FUNCTION\n",
        ),
        0,
        "42\n",
        Some("Helper.bn"),
    );
}
