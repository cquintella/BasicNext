// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Critical security and hostile-input boundary tests (DEC-70, DEC-71):
//! - Frontend lexer, parser, semantic analyzer, and BN IR validator must
//!   reject adversarial inputs cleanly with typed diagnostics and never panic.
//! - `bni check`, `bnc --emit ir`, `bni lsp`, and `bni dap` must reject
//!   binary garbage, invalid UTF-8, NUL bytes, extreme nesting, and malformed
//!   or oversized protocol frames without panicking, crashing, or hanging.

#![allow(
    clippy::uninlined_format_args,
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

use std::fs;
use std::time::Duration;

use bn_frontend::{lexer::lex, lowering::lower_validated, parser::parse, semantic::analyze};
use bn_source::SourceFile;
use support::{TestDir, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(15);

fn run_pipeline_must_not_panic(label: &str, source: &str) {
    let outcome = std::panic::catch_unwind(|| {
        let file = SourceFile::new(label, source);
        let tokens = lex(&file)?;
        let program = parse(&tokens)?;
        let model = analyze(&program)?;
        lower_validated(&program, &model)
    });
    assert!(
        outcome.is_ok(),
        "frontend/IR pipeline panicked on hostile input '{label}'"
    );
}

#[test]
fn frontend_and_ir_validator_reject_hostile_programs_without_panicking() {
    // Run on a 16 MiB stack (matching `bni`/`bnr`'s `COMMAND_STACK` contract)
    // so unoptimized debug recursion at depths below `NESTING_DEPTH = 256`
    // does not trip cargo test's 2 MiB worker stack.
    let handle = std::thread::Builder::new()
        .name("hostile-frontend".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run_hostile_frontend_cases)
        .expect("spawn hostile-frontend thread");
    handle.join().expect("hostile-frontend thread panicked");
}

fn run_hostile_frontend_cases() {
    let deep_parens = format!(
        "FUNCTION Start() AS VOID\nLET x AS INTEGER = {}1{}\nEND FUNCTION\n",
        "(".repeat(300),
        ")".repeat(300)
    );
    let deep_ifs = format!(
        "FUNCTION Start() AS VOID\n{}PRINT 1\n{}END FUNCTION\n",
        "IF TRUE THEN\n".repeat(200),
        "END IF\n".repeat(200)
    );
    let long_ident = format!(
        "FUNCTION Start() AS VOID\nLET {} AS INTEGER = 1\nEND FUNCTION\n",
        "a".repeat(64 * 1024)
    );
    let wide_union = format!(
        "FUNCTION Start() AS VOID\nLET x AS {} = 1\nEND FUNCTION\n",
        vec!["INTEGER"; 128].join(" OR ")
    );
    let cyclic_classes = "\
CLASS A EXTENDS B
END CLASS
CLASS B EXTENDS C
END CLASS
CLASS C EXTENDS A
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
    let huge_vector =
        "FUNCTION Start() AS VOID\nLET v AS INTEGER[999999999999999999]\nEND FUNCTION\n";
    let nested_dims = format!(
        "FUNCTION Start() AS VOID\nLET v AS INTEGER{}\nEND FUNCTION\n",
        "[2]".repeat(64)
    );
    let embedded_nul = "FUNCTION Start() AS VOID\nPRINT \"hello\0world\"\nEND FUNCTION\n";
    let unterminated_str = "FUNCTION Start() AS VOID\nPRINT \"unterminated";
    let mismatched_ends = "CLASS A\nFUNCTION F() AS VOID\nIF TRUE THEN\nEND CLASS\nEND FUNCTION\n";
    let bogus_import = "IMPORT ../../../etc/passwd AS P\nFUNCTION Start() AS VOID\nEND FUNCTION\n";
    let empty_input = "";

    let cases: &[(&str, &str)] = &[
        ("deep_parens", &deep_parens),
        ("deep_ifs", &deep_ifs),
        ("long_ident", &long_ident),
        ("wide_union", &wide_union),
        ("cyclic_classes", cyclic_classes),
        ("huge_vector", huge_vector),
        ("nested_dims", &nested_dims),
        ("embedded_nul", embedded_nul),
        ("unterminated_str", unterminated_str),
        ("mismatched_ends", mismatched_ends),
        ("bogus_import", bogus_import),
        ("empty_input", empty_input),
    ];

    for &(label, source) in cases {
        run_pipeline_must_not_panic(label, source);
    }

    // Truncating a real program at every byte boundary must never panic.
    let valid_seed = "\
CLASS Box
    PUBLIC x AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER)
        SELF.x = v
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET b AS Box = NEW Box(7)
    PRINT b.x
END FUNCTION
";
    for cut in 0..valid_seed.len() {
        if valid_seed.is_char_boundary(cut) {
            run_pipeline_must_not_panic("truncated_prefix", &valid_seed[..cut]);
        }
    }
}

#[test]
fn bni_and_bnc_reject_binary_garbage_and_extreme_nesting_without_panicking() {
    let dir = TestDir::new("hostile-cli").expect("create temp dir");
    let invalid_utf8 = dir.path().join("bad_utf8.bn");
    fs::write(
        &invalid_utf8,
        b"\xff\xfe\xfdFUNCTION Start() AS VOID\nEND FUNCTION\n",
    )
    .expect("write invalid utf8");

    let nul_file = dir.path().join("nul.bn");
    fs::write(
        &nul_file,
        b"FUNCTION Start() AS VOID\nPRINT \"a\0b\"\nEND FUNCTION\n",
    )
    .expect("write nul");

    let deep_file = dir.path().join("deep.bn");
    let deep_src = format!(
        "FUNCTION Start() AS VOID\nLET x AS INTEGER = {}1{}\nEND FUNCTION\n",
        "(".repeat(400),
        ")".repeat(400)
    );
    fs::write(&deep_file, deep_src).expect("write deep");

    for path in [&invalid_utf8, &nul_file, &deep_file] {
        let mut check_cmd = bni();
        check_cmd.arg("check").arg(path);
        let mut check_out = run(&mut check_cmd, None, TIMEOUT).expect("run bni check");
        check_out.accept_expected_status();
        let check_err = String::from_utf8_lossy(&check_out.stderr);
        assert!(
            !check_out.status.success(),
            "bni check must reject {}",
            path.display()
        );
        assert!(
            !check_err.contains("panicked at"),
            "bni check panicked on {}: {check_err}",
            path.display()
        );

        let mut emit_cmd = bnc();
        emit_cmd.args(["--emit", "ir"]).arg(path);
        let mut emit_out = run(&mut emit_cmd, None, TIMEOUT).expect("run bnc --emit ir");
        emit_out.accept_expected_status();
        let emit_err = String::from_utf8_lossy(&emit_out.stderr);
        assert!(
            !emit_out.status.success(),
            "bnc --emit ir must reject {}",
            path.display()
        );
        assert!(
            !emit_err.contains("panicked at"),
            "bnc --emit ir panicked on {}: {emit_err}",
            path.display()
        );
    }
}

fn frame(json: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{json}", json.len()).into_bytes()
}

#[test]
fn lsp_and_dap_servers_reject_hostile_framing_and_payloads_without_panicking() {
    let oversized = b"Content-Length: 999999999\r\n\r\n{}".to_vec();
    let negative = b"Content-Length: -5\r\n\r\n{}".to_vec();
    let non_numeric = b"Content-Length: abc\r\n\r\n{}".to_vec();
    let truncated_body = b"Content-Length: 50\r\n\r\n{\"jsonrpc\":\"2.0\"".to_vec();
    let invalid_utf8_body = b"Content-Length: 4\r\n\r\n\xff\xfe\xfd\xfc".to_vec();
    let malformed_json = frame("{not valid json");
    let lsp_out_of_order = [
        frame(r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///missing.bn","version":2},"contentChanges":[{"range":{"start":{"line":9999,"character":9999},"end":{"line":9999,"character":9999}},"text":"x"}]}}"#),
        frame(r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#),
        frame(r#"{"jsonrpc":"2.0","method":"exit"}"#),
    ]
    .concat();
    let dap_out_of_order = [
        frame(r#"{"seq":1,"type":"request","command":"stackTrace","arguments":{"threadId":999}}"#),
        frame(r#"{"seq":2,"type":"request","command":"disconnect"}"#),
    ]
    .concat();

    let lsp_payloads: &[(&str, &[u8])] = &[
        ("oversized", &oversized),
        ("negative", &negative),
        ("non_numeric", &non_numeric),
        ("truncated_body", &truncated_body),
        ("invalid_utf8_body", &invalid_utf8_body),
        ("malformed_json", &malformed_json),
        ("out_of_order_didChange", &lsp_out_of_order),
    ];
    for &(label, payload) in lsp_payloads {
        let mut cmd = bni();
        cmd.arg("lsp");
        let mut out = run(&mut cmd, Some(payload), TIMEOUT).expect("run bni lsp");
        out.accept_expected_status();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains("panicked at"),
            "bni lsp panicked on '{label}': {stderr}"
        );
        assert!(
            out.status.code().is_some(),
            "bni lsp terminated by signal on '{label}'"
        );
    }

    let dap_payloads: &[(&str, &[u8])] = &[
        ("oversized", &oversized),
        ("negative", &negative),
        ("non_numeric", &non_numeric),
        ("truncated_body", &truncated_body),
        ("invalid_utf8_body", &invalid_utf8_body),
        ("malformed_json", &malformed_json),
        ("out_of_order_stackTrace", &dap_out_of_order),
    ];
    for &(label, payload) in dap_payloads {
        let mut cmd = bni();
        cmd.arg("dap");
        let mut out = run(&mut cmd, Some(payload), TIMEOUT).expect("run bni dap");
        out.accept_expected_status();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains("panicked at"),
            "bni dap panicked on '{label}': {stderr}"
        );
        assert!(
            out.status.code().is_some(),
            "bni dap terminated by signal on '{label}'"
        );
    }
}
