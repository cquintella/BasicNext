// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Integration test suite for the `bnr` interactive REPL executable.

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
    fmt::Write as _,
    io::Write,
    process::{Command, Stdio},
};

#[path = "../../../tests/support/test_directory.rs"]
mod test_directory;

use test_directory::TestDirectory;

fn bnr_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_bnr"))
}

fn run_piped_session(input: &str) -> (i32, String, String) {
    run_piped_bytes(input.as_bytes())
}

fn run_piped_bytes(input: &[u8]) -> (i32, String, String) {
    let mut child = bnr_cmd()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bnr");

    {
        let stdin = child.stdin.as_mut().expect("stdin handle");
        stdin.write_all(input).expect("write to stdin");
    }

    let output = child.wait_with_output().expect("wait for bnr");
    let status_code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (status_code, stdout, stderr)
}

#[test]
fn bnr_source_input_recovers_after_invalid_utf8_in_a_pending_turn() {
    let (status, out, err) =
        run_piped_bytes(b"LET NAME AS STRING = \"CARLOS\"\nIF TRUE THEN\n\xff\nPRINT NAME\n");
    assert_eq!(status, 2, "{err}");
    assert_eq!(out, "CARLOS\n");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("invalid UTF-8"), "{err}");
}

#[test]
fn bnr_source_input_checks_the_exact_turn_budget_and_recovers() {
    let limit = 8 * 1024 * 1024;
    let line = |length: usize| format!("//{}\n", " ".repeat(length - 3));
    let accepted = line(limit);
    let oversized = line(limit + 1);
    let pending = "IF TRUE THEN\n";
    let over_budget = line(limit + 1 - pending.len());
    let (status, out, err) = run_piped_session(&format!(
        "LET NAME AS STRING = \"CARLOS\"\n{accepted}{oversized}PRINT NAME\n{pending}{over_budget}PRINT NAME\n"
    ));
    assert_eq!(status, 2, "{err}");
    assert_eq!(out, "CARLOS\nCARLOS\n");
    assert_eq!(err.lines().count(), 2, "{err}");
    assert_eq!(err.matches("8388608").count(), 2, "{err}");
}

#[test]
fn bnr_source_input_reports_incomplete_turn_at_eof() {
    let (status, out, err) = run_piped_session("IF TRUE THEN\n    PRINT 1");
    assert_eq!(status, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("incomplete turn"), "{err}");
}

#[cfg(unix)]
#[test]
fn bnr_source_input_read_error_is_not_eof() {
    let directory = std::fs::File::open(std::env::temp_dir()).expect("open temp directory");
    let output = bnr_cmd()
        .stdin(Stdio::from(directory))
        .output()
        .expect("run bnr with a read error on stdin");
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{err}");
    assert!(err.contains("cannot read REPL input"), "{err}");
}

#[test]
fn bnr_version_and_help_flags() {
    let output = bnr_cmd().arg("--version").output().expect("bnr --version");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("bnr 0.7."));

    let output = bnr_cmd().arg("--help").output().expect("bnr --help");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Interactive Read-Eval-Print Loop (REPL) for Basic Next."));
    assert!(stdout.contains("--no-filesystem"));
    assert!(stdout.contains("--sandbox"));
}

#[test]
fn bnr_evaluates_piped_expressions_and_types() {
    let input = "10 + 25\n:type 10 + 25\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("35 : INT32"));
    assert!(stdout.contains("INT32"));
}

#[test]
fn bnr_preserves_variables_across_turns() {
    let input = "LET a AS INTEGER = 100\nLET b AS INTEGER = 50\nPRINT a - b\n:bindings\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("50\n"));
    assert!(stdout.contains("Active bindings:"));
    assert!(stdout.contains("LET a AS INT32 [ALIVE]"));
    assert!(stdout.contains("LET b AS INT32 [ALIVE]"));
}

#[test]
fn bnr_accumulates_multiline_functions_and_classes() {
    let input = "\
FUNCTION Factorial(n AS INTEGER) AS INTEGER
    IF n <= 1 THEN
        RETURN 1
    END IF
    RETURN n * Factorial(n - 1)
END FUNCTION
Factorial(5)
:quit
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("120 : INT32"));
}

#[test]
fn bnr_recovers_after_lexical_errors_in_piped_turns() {
    for greeting in ["ÖI", "OI"] {
        let (status, out, err) = run_piped_session(&format!(
            "LET NAME AS STRING = \"CARLOS\"\nPRINT ({greeting} \"+ NAME)\nPRINT NAME\n"
        ));
        assert_eq!(status, 2, "{err}");
        assert_eq!(out.trim(), "CARLOS");
        assert_eq!(err.matches("error[E0001]").count(), 1, "{err}");
    }
}

#[test]
fn bnr_recovers_gracefully_from_syntax_and_runtime_errors() {
    let input = "\
LET base AS INTEGER = 42
THIS IS NOT VALID BASIC NEXT
LET divider AS INTEGER = 0
PRINT base DIV divider
PRINT base + 8
:quit
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.contains("syntax error") || stderr.contains("Syntax error"));
    assert!(stderr.contains("DIVISION_BY_ZERO") || stderr.contains("Division by zero"));
    assert!(stdout.contains("50\n"));
}

#[test]
fn bnr_meta_commands_and_load_file() {
    let temp_dir = std::env::temp_dir();
    let script_path = temp_dir.join(format!("bnr_test_script_{}.bn", std::process::id()));
    std::fs::write(
        &script_path,
        "FUNCTION Tripled(x AS INTEGER) AS INTEGER\n    RETURN x * 3\nEND FUNCTION\n",
    )
    .expect("write test script");

    let input = format!(
        ":policy\n:load {}\nTripled(7)\n:reset\n:bindings\n:quit\n",
        script_path.display()
    );
    let (code, stdout, stderr) = run_piped_session(&input);
    let _ = std::fs::remove_file(&script_path);

    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("Active execution policy:"));
    assert!(stdout.contains("21 : INT32"));
    assert!(stdout.contains("Session state reset."));
    assert!(stdout.contains("No user bindings in current session."));
}

#[test]
fn bnr_underscore_and_structured_vectors() {
    let input = "10 + 20\n_ * 2\n[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("30 : INT32"));
    assert!(stdout.contains("60 : INT32"));
    assert!(stdout.contains("[0]: 1"));
    assert!(stdout.contains("[9]: 10"));
    assert!(stdout.contains("INT32[10]"));
}

#[test]
fn bnr_arc_and_bench_inspection() {
    let input = ":arc\n:bench 10 + 20\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("ARC Memory Panel:"));
    assert!(stdout.contains("live objects:"));
    assert!(stdout.contains("Benchmarking '10 + 20' (100 iterations):"));
    assert!(stdout.contains("min:"));
    assert!(stdout.contains("median:"));
    assert!(stdout.contains("mean:"));
}

#[test]
fn bnr_ir_and_cfg_inspection() {
    let input = ":ir 15 + 25\n:cfg 15 + 25\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("Validated BN IR:"));
    assert!(stdout.contains("Control Flow Graph:"));
    assert!(stdout.contains("block #0:"));
}

#[test]
fn bnr_doc_symbol_lookup() {
    let input = ":doc HOST.Net\n:quit\n";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("TCPConnect"));
    assert!(stdout.contains("TCPListen"));
}

#[test]
fn bnr_export_and_native_compilation() {
    let directory = TestDirectory::new("bnr-export");
    let export_path = directory.join("session.bn");
    let bin_path = directory.join("session");

    let input = format!(
        "FUNCTION AddTen(n AS INTEGER) AS INTEGER\n    RETURN n + 10\nEND FUNCTION\nPRINT AddTen(32)\n:export {}\n:quit\n",
        export_path.display()
    );
    let (code, stdout, stderr) = run_piped_session(&input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.contains("42\n"));
    assert!(stdout.contains("Session exported to"));
    assert!(export_path.is_file());

    let target_dir = std::path::Path::new(env!("CARGO_BIN_EXE_bnr"))
        .parent()
        .expect("target debug dir");
    let interpreter_bin = target_dir.join("bni");
    let compiler_bin = target_dir.join("bnc");

    // 1. Verify with bni check
    let check_out = Command::new(&interpreter_bin)
        .arg("check")
        .arg(&export_path)
        .output()
        .expect("bni check export");
    assert_eq!(
        check_out.status.code(),
        Some(0),
        "bni check failed: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );

    // 2. Compile natively with bnc
    let bnc_out = Command::new(&compiler_bin)
        .arg(&export_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("bnc compile export");
    assert_eq!(
        bnc_out.status.code(),
        Some(0),
        "bnc failed: {}",
        String::from_utf8_lossy(&bnc_out.stderr)
    );
    assert!(bin_path.is_file());

    // 3. Run compiled native binary
    let run_out = Command::new(&bin_path)
        .output()
        .expect("run compiled binary");
    assert_eq!(run_out.status.code(), Some(0));
    let run_stdout = String::from_utf8_lossy(&run_out.stdout);
    assert_eq!(run_stdout.trim(), "42");
}

#[test]
fn bnr_accumulates_exported_classes_and_method_calls() {
    let input = "\
EXPORT CLASS Counter
    PUBLIC STATIC FUNCTION Sum(a AS INTEGER, b AS INTEGER) AS INTEGER
        RETURN a + b
    END FUNCTION
END CLASS
Counter.Sum(15, 27)
:quit
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(code, 0);
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert!(stdout.contains("42 : INT32"));
}

#[test]
fn bnr_non_interactive_exits_with_error_code_on_syntax_error() {
    let input = "THIS IS NOT VALID BASIC NEXT\n";
    let (code, _stdout, stderr) = run_piped_session(input);
    assert_ne!(code, 0);
    assert!(stderr.contains("syntax error") || stderr.contains("Syntax error"));
}

#[derive(Debug)]
struct FixtureLine {
    prompt: String,
    content: String,
}

#[derive(Debug)]
struct FixtureTurn {
    lines: Vec<FixtureLine>,
    expected_outputs: Vec<String>,
    expected_error: Option<String>,
}

fn parse_fixture(content: &str) -> Vec<FixtureTurn> {
    let mut turns = Vec::new();
    let mut current_turn: Option<FixtureTurn> = None;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim_end();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }

        if let Some(cmd) = trimmed.strip_prefix("bnr> ") {
            if let Some(turn) = current_turn.take() {
                turns.push(turn);
            }
            current_turn = Some(FixtureTurn {
                lines: vec![FixtureLine {
                    prompt: "bnr> ".to_string(),
                    content: cmd.to_string(),
                }],
                expected_outputs: Vec::new(),
                expected_error: None,
            });
        } else if let Some(cmd) = trimmed.strip_prefix("...> ") {
            if let Some(ref mut turn) = current_turn {
                turn.lines.push(FixtureLine {
                    prompt: "...> ".to_string(),
                    content: cmd.to_string(),
                });
            } else {
                panic!("Encountered continuation prompt '...>' without preceding 'bnr>'");
            }
        } else if let Some(err) = trimmed.strip_prefix("!error") {
            if let Some(ref mut turn) = current_turn {
                turn.expected_error = Some(err.trim().to_string());
            }
        } else if let Some(ref mut turn) = current_turn {
            turn.expected_outputs.push(trimmed.to_string());
        }
    }

    if let Some(turn) = current_turn {
        turns.push(turn);
    }

    turns
}

#[allow(clippy::too_many_lines)]
fn run_fixture(path: &std::path::Path) {
    let content = std::fs::read_to_string(path).expect("read fixture file");
    let turns = parse_fixture(&content);

    let mut interpreter = bn_interpret_driver::options::InterpreterOptions::default();
    let options =
        bn_cli::options::parse_options(vec!["<repl>".to_string()].into_iter(), &mut interpreter)
            .expect("parse options");

    let mut session =
        bnr::session::ReplSession::new(&options, &interpreter).expect("initialize ReplSession");

    let mut buffer = String::new();

    for (turn_idx, turn) in turns.iter().enumerate() {
        let mut turn_stdout = String::new();
        let mut turn_stderr = String::new();

        for line in &turn.lines {
            let current_prompt = if buffer.is_empty() {
                bnr::repl::PROMPT_READY
            } else {
                bnr::repl::PROMPT_COLLECTING
            };
            assert_eq!(
                current_prompt,
                line.prompt,
                "Fixture '{}' turn {}: expected prompt '{}', but session was '{}'",
                path.display(),
                turn_idx + 1,
                line.prompt,
                current_prompt
            );

            if buffer.is_empty() && bnr::commands::is_meta_command(&line.content) {
                let mut out_bytes = Vec::new();
                let mut err_bytes = Vec::new();
                let action = bnr::commands::handle_meta_command_to(
                    &line.content,
                    &mut session,
                    &options,
                    &interpreter,
                    &mut out_bytes,
                    &mut err_bytes,
                );
                turn_stdout.push_str(&String::from_utf8_lossy(&out_bytes));
                turn_stderr.push_str(&String::from_utf8_lossy(&err_bytes));
                if action == bnr::commands::CommandAction::Quit {
                    return;
                }
                continue;
            }

            buffer.push_str(&line.content);
            buffer.push('\n');

            match session.classify(&buffer) {
                bn_frontend::session::SubmissionCompleteness::Incomplete { .. } => {
                    // Waiting for more lines in the multi-line block
                }
                bn_frontend::session::SubmissionCompleteness::Invalid { diagnostic, .. } => {
                    let source_file = bn_source::SourceFile::new("<session-classify>", &buffer);
                    let formatted = bn_cli::diagnostics::present_diagnostic(
                        &diagnostic,
                        &source_file,
                        None,
                        &options,
                    );
                    turn_stderr.push_str(&formatted);
                    buffer.clear();
                }
                bn_frontend::session::SubmissionCompleteness::Complete { .. } => {
                    match session.execute(&buffer, &options) {
                        bnr::session::ExecutionOutcome::Success {
                            stdout,
                            result_value,
                            result_type,
                            structured_preview,
                            ..
                        } => {
                            if let Some(preview) = structured_preview {
                                if let Some(ty) = result_type {
                                    let _ = writeln!(turn_stdout, "{preview} : {ty}");
                                } else {
                                    let _ = writeln!(turn_stdout, "{preview}");
                                }
                            } else {
                                if !stdout.is_empty() {
                                    turn_stdout.push_str(&stdout);
                                }
                                if let (Some(val), Some(ty)) = (result_value, result_type) {
                                    let _ = writeln!(turn_stdout, "{val} : {ty}");
                                }
                            }
                        }
                        bnr::session::ExecutionOutcome::Failure { stdout, diagnostic } => {
                            if !stdout.is_empty() {
                                turn_stdout.push_str(&stdout);
                            }
                            if let Some(diag) = diagnostic {
                                turn_stderr.push_str(&diag);
                            }
                        }
                    }
                    buffer.clear();
                }
            }
        }

        for expected in &turn.expected_outputs {
            assert!(
                turn_stdout.contains(expected),
                "Fixture '{}' turn {}: expected stdout to contain '{}', but got stdout:\n{}\nstderr:\n{}",
                path.display(),
                turn_idx + 1,
                expected,
                turn_stdout,
                turn_stderr
            );
        }

        if let Some(ref expected_err) = turn.expected_error {
            assert!(
                turn_stderr.contains(expected_err) || turn_stdout.contains(expected_err),
                "Fixture '{}' turn {}: expected error '{}', but got stdout:\n{}\nstderr:\n{}",
                path.display(),
                turn_idx + 1,
                expected_err,
                turn_stdout,
                turn_stderr
            );
        }
    }
}

#[test]
fn bnr_all_transcript_fixtures() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixtures_dir = manifest_dir.join("tests/fixtures");
    assert!(fixtures_dir.is_dir(), "fixtures dir exists");

    let mut entries: Vec<_> = std::fs::read_dir(&fixtures_dir)
        .expect("read fixtures dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "repl"))
        .collect();
    entries.sort();

    assert!(!entries.is_empty(), "found .repl fixtures");
    for fixture_path in &entries {
        run_fixture(fixture_path);
    }
}

#[test]
fn bnr_history_retains_last_error_and_subsequent_successes() {
    use bnr::history::BnrHistory;
    use rustyline::history::History as _;
    use rustyline::history::SearchDirection;

    let mut history = BnrHistory::new();
    assert!(history.record_success("LET a = 10").unwrap());
    assert!(history.record_success("LET b = 20").unwrap());
    history.record_failure("LET c = 30 + broken_expr");

    assert_eq!(history.len(), 3);

    let turn1 = history.get(2, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(turn1.entry, "LET c = 30 + broken_expr");

    let turn2 = history.get(1, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(turn2.entry, "LET b = 20");

    let turn3 = history.get(0, SearchDirection::Reverse).unwrap().unwrap();
    assert_eq!(turn3.entry, "LET a = 10");

    history.record_failure("LET d = broken_again");
    assert_eq!(history.len(), 3);

    assert_eq!(
        history
            .get(2, SearchDirection::Reverse)
            .unwrap()
            .unwrap()
            .entry,
        "LET d = broken_again"
    );
    assert_eq!(
        history
            .get(1, SearchDirection::Reverse)
            .unwrap()
            .unwrap()
            .entry,
        "LET b = 20"
    );

    assert!(history.record_success("LET d = 40").unwrap());
    assert_eq!(history.len(), 3);

    assert_eq!(
        history
            .get(2, SearchDirection::Reverse)
            .unwrap()
            .unwrap()
            .entry,
        "LET d = 40"
    );
    assert_eq!(
        history
            .get(1, SearchDirection::Reverse)
            .unwrap()
            .unwrap()
            .entry,
        "LET b = 20"
    );
    assert_eq!(
        history
            .get(0, SearchDirection::Reverse)
            .unwrap()
            .unwrap()
            .entry,
        "LET a = 10"
    );
}

/// A failed turn is reported at its own line and column, shows the turn's
/// source line, and ends its report with a newline (ide-tooling.md: the same
/// spans as `bni check`).
#[test]
fn a_failed_turn_is_reported_in_the_turn_and_ends_its_line() {
    let (_, stdout, stderr) = run_piped_session("PRINT 1\nPRINT zz\nPRINT 2\n");
    assert_eq!(stdout, "1\n2\n");
    assert!(stderr.contains("<session>:1:7"), "{stderr}");
    assert!(stderr.contains("1 | PRINT zz"), "{stderr}");
    assert!(stderr.ends_with('\n'), "{stderr:?}");
}

/// EOF during a continued turn is a tool error. Completed turns still print.
#[test]
fn an_incomplete_turn_at_end_of_input_reports_its_diagnostic() {
    let (status, stdout, stderr) =
        run_piped_session("PRINT 1\nFOR i AS INTEGER = 1 TO 2\n    PRINT i\nNEXT i\n");
    assert_eq!(stdout, "1\n");
    assert_ne!(status, 0);
    assert!(stderr.contains("error[BNR_INCOMPLETE_TURN]"), "{stderr}");
    assert!(stderr.ends_with('\n'), "{stderr:?}");
}

/// `EPRINT` is the REPL's error output: its line reaches standard error,
/// `PRINT` stays on standard output (console.md, "Stream macros").
#[test]
fn bnr_writes_eprint_to_standard_error() {
    let (code, stdout, stderr) = run_piped_session("PRINT \"a\"\nEPRINT \"b\", 1\n");
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains("a\n") && !stdout.contains("b 1"),
        "{stdout}"
    );
    assert_eq!(stderr, "b 1\n");
}

/// A variable whose vector has a computed length is carried with the lengths
/// its declaration evaluated, as they were.
#[test]
fn a_vector_of_computed_length_is_carried_across_turns() {
    let input = "LET n AS INTEGER = 2
LET v AS INTEGER[n] = [1, 2]
n = 5
v[0] = 9
PRINT v, LEN(v)
v = [3, 4]
LET w AS INTEGER[n - 3][2] = [[1, 2], [3, 4]]
LET zeros AS INTEGER[n - 2]
w[1] = [5, 6]
PRINT w, zeros, n
LET v AS INTEGER[3] = [7, 8, 9]
LET same AS INTEGER[3] = v
PRINT same
:bindings
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(stderr, "");
    assert_eq!(code, 0);
    for expected in [
        "[9, 2] 2\n",
        "[[1, 2], [5, 6]] [0, 0, 0] 5\n",
        "[7, 8, 9]\n",
        "LET w AS INT32[][2] [ALIVE]",
        "LET zeros AS INT32[] [ALIVE]",
        "LET v AS INT32[3] [ALIVE]",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
}

/// An alternative keeps the lengths it declared while it holds `NULL`.
#[test]
fn an_alternative_of_computed_length_is_carried_across_turns() {
    let input = "LET n AS INTEGER = 2
LET v AS STRING[n] OR NULL = NULL
LET u AS INTEGER[n] OR STRING = \"text\"
n = 7
v = [\"a\", \"b\"]
IF v IS STRING[] THEN
    v[1] = \"c\"
    PRINT v
END IF
v = [\"only\"]
PRINT v, n
u = [1, 2]
PRINT u
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert_eq!(stderr.matches("error[").count(), 1, "{stderr}");
    assert!(stderr.contains("error[VECTOR_LENGTH_MISMATCH]"), "{stderr}");
    assert_eq!(stdout.matches("[a, c]").count(), 2, "{stdout}");
    assert!(
        stdout.contains("7\n") && stdout.contains("[1, 2]\n"),
        "{stdout}"
    );
}

/// A later turn finds the member that an earlier one stored.
#[test]
fn the_member_of_two_vectors_is_carried_across_turns() {
    let input = "LET n AS INTEGER = 2
LET c AS INTEGER[n] = [1, 2]
LET v AS INTEGER[2] OR INTEGER[n] OR NULL = c
n = 7
PRINT \"computed\", v IS INTEGER[2], v IS INTEGER[]
v = [3, 4]
PRINT \"written\", v IS INTEGER[2], v IS INTEGER[]
LET w AS INTEGER[2] OR INTEGER[3] = [5, 6, 7]
v
PRINT \"last\", _ IS INTEGER[2], w IS INTEGER[3], w IS INTEGER[2], v = c
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert!(!stderr.contains("error["), "{stderr}");
    for line in [
        "computed FALSE TRUE\n",
        "written TRUE TRUE\n",
        "last TRUE TRUE FALSE FALSE\n",
    ] {
        assert!(stdout.contains(line), "{line}: {stdout}");
    }
}

/// A mismatch ends its own turn only, and the length stays a computed one.
#[test]
fn a_vector_of_computed_length_keeps_its_type_and_its_length() {
    let input = "LET n AS INTEGER = 2
LET v AS INTEGER[n] = [1, 2]
n = 3
v = [1, 2, 3]
LET fixed AS INTEGER[2] = v
LET next AS INTEGER[n] = v
PRINT v
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert_eq!(stderr.matches("error[").count(), 3, "{stderr}");
    assert_eq!(
        stderr.matches("error[VECTOR_LENGTH_MISMATCH]").count(),
        2,
        "{stderr}"
    );
    assert!(stderr.contains("error[TYPE_MISMATCH]"), "{stderr}");
    assert!(stdout.contains("[1, 2]\n"), "{stdout}");
}

/// `_` holds the value of an expression turn when its type is a vector of
/// computed length, alone, as a row, in a literal or in an alternative.
#[test]
fn the_last_value_may_be_a_vector_of_computed_length() {
    let input = "LET n AS INTEGER = 2
LET v AS INTEGER[n] = [1, 2]
LET w AS INTEGER[n][n + 1] = [[1, 2, 3], [4, 5, 6]]
LET a AS STRING[n] OR NULL = [\"a\", \"b\"]
LET none AS STRING[n] OR NULL = NULL
LET zero AS INTEGER[n - 2]
v
PRINT \"v\", _, LEN(_)
_[0] = 9
_
PRINT \"copy\", _, v
w
PRINT \"w\", _, LEN(_[1])
w[1]
PRINT \"row\", _
[v, v]
PRINT \"rows\", _
a
PRINT \"a\", _, _ IS NULL
none
PRINT \"none\", _, _ IS NULL
zero
PRINT \"zero\", _, LEN(_)
5
PRINT \"scalar\", _
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!(stderr, "");
    assert_eq!(code, 0);
    for expected in [
        "v [1, 2] 2\n",
        "copy [9, 2] [1, 2]\n",
        "w [[1, 2, 3], [4, 5, 6]] 3\n",
        "row [4, 5, 6]\n",
        "rows [[1, 2], [1, 2]]\n",
        "a [a, b] FALSE\n",
        "none NULL TRUE\n",
        "zero [] 0\n",
        "scalar 5\n",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
}

/// The expression runs once, and only the session may bind a vector without a
/// length: the same `LET` typed in a turn is refused.
#[test]
fn the_last_value_is_evaluated_once_and_opens_no_declaration() {
    let input = "LET n AS INTEGER = 2
LET w AS INTEGER[n][n] = [[1, 2], [3, 4]]
FUNCTION Pick() AS INTEGER
    PRINT \"picked\"
    RETURN 1
END FUNCTION
w[Pick()]
PRINT \"last\", _
LET _ AS INTEGER[] = w[0]
LET x AS INTEGER[] = w[0]
PRINT \"last\", _
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert_eq!(stdout.matches("picked\n").count(), 1, "{stdout}");
    assert_eq!(stdout.matches("last [3, 4]\n").count(), 2, "{stdout}");
    assert_eq!(
        stderr.matches("error[INVALID_VECTOR_TYPE]").count(),
        2,
        "{stderr}"
    );
    assert_eq!(stderr.matches("error[").count(), 2, "{stderr}");
}

/// The preview of a vector shows the value after what its expression printed.
#[test]
fn a_previewed_value_keeps_what_its_expression_printed() {
    let input = "LET w AS INTEGER[2][2] = [[1, 2], [3, 4]]
FUNCTION Pick() AS INTEGER
    PRINT \"picked\"
    RETURN 1
END FUNCTION
w[Pick()]
";
    let (code, stdout, stderr) = run_piped_session(input);
    assert_eq!((code, stderr.as_str()), (0, ""));
    assert_eq!(stdout, "picked\n[3, 4] : INT32[2]\n");
}

/// Each name of a destructuring `LET` stays for the later turns as the name
/// of any other `LET` (ide-tooling.md, "Carried bindings").
#[test]
fn a_destructuring_let_carries_each_of_its_names() {
    let input = "STRUCT Site
    name AS STRING
    port AS INTEGER
END STRUCT
LET n AS INTEGER = 2
LET v AS INTEGER[2] = [1, 2]
LET [a, b] = v
a = a + 10
PRINT \"vector\", a, b, v
LET long AS INT64[2] = [1, 2]
LET [wide AS INT64, other AS INT64 OR NULL] = long
PRINT \"typed\", wide, other IS INT64
LET s AS Site = [\"host\", 80]
LET [port, name] = s
PRINT \"struct\", name, port
LET grid AS INTEGER[n][n] = [[1, 2], [3, 4]]
LET [top, bottom] = grid
n = 9
top[0] = 7
PRINT \"rows\", top, LEN(bottom), grid
LET p AS POINTER TO INTEGER[2] = NEW INTEGER[2]
LET [p0, p1] = p
PRINT \"region\", p0, p1
LET [a, extra] = [5, 6]
PRINT \"again\", a, b, extra
LET b AS STRING = \"text\"
PRINT \"replaced\", a, b
:bindings
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert!(!stderr.contains("error["), "{stderr}");
    for expected in [
        "vector 11 2 [1, 2]\n",
        "typed 1 TRUE\n",
        "struct host 80\n",
        "rows [7, 2] 2 [[1, 2], [3, 4]]\n",
        "region 0 0\n",
        "again 5 2 6\n",
        "replaced 5 text\n",
        "LET wide AS INT64 [ALIVE]",
        "LET bottom AS INT32[] [ALIVE]",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
}

/// A name local to a block of the turn is not carried, and one that a turn
/// that fails would define leaves the earlier one.
#[test]
fn a_destructuring_let_in_a_block_or_a_failed_turn_carries_nothing() {
    let input = "LET v AS INTEGER[2] = [1, 2]
LET [kept, other] = v
IF TRUE THEN
    LET [inner, second] = v
    PRINT \"inside\", inner + second
END IF
PRINT inner
LET [kept, other] = [1, 2, 3]
PRINT \"still\", kept, other
";
    let (_, stdout, stderr) = run_piped_session(input);
    assert_eq!(stderr.matches("error[").count(), 2, "{stderr}");
    assert!(stderr.contains("error[NAME_NOT_FOUND]"), "{stderr}");
    assert!(stderr.contains("error[TYPE_MISMATCH]"), "{stderr}");
    assert!(stdout.contains("inside 3\n"), "{stdout}");
    assert!(stdout.contains("still 1 2\n"), "{stdout}");
}
