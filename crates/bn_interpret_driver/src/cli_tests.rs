// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `bni` entry point in process: subcommands, option rules, `run` and
//! `eval`, and every shipped HOST provider through the BN calls that reach
//! it. A program checks its own results and answers with its exit status
//! (`Start() AS INTEGER`), so a wrong value is a distinct nonzero code.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cli::{Protocols, main};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

const VERSION: &str = "bni test";
const LANGUAGE_ERROR: u8 = 1;
const TOOL_ERROR: u8 = 2;

#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature is cli::Protocols::lsp"
)]
fn protocol_ok() -> Result<ExitCode, String> {
    Ok(ExitCode::SUCCESS)
}

fn protocol_failed() -> Result<(), String> {
    Err("transport closed".into())
}

fn no_entry(_: Option<&Path>) {}

const PROTOCOLS: Protocols = Protocols {
    lsp: protocol_ok,
    dap: protocol_failed,
    libraries: crate::test_support::register_outside,
    program_entry: no_entry,
};

fn bni(arguments: &[&str]) -> ExitCode {
    main(
        VERSION,
        arguments.iter().map(ToString::to_string).collect(),
        PROTOCOLS,
    )
}

/// A private directory with one program, removed on drop.
struct Program {
    dir: PathBuf,
}

impl Program {
    fn new(label: &str, source: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bn-interpret-driver-{label}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("program directory");
        std::fs::write(dir.join("main.bn"), source).expect("source");
        Self { dir }
    }

    fn source(&self) -> String {
        self.path("main.bn")
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs `source` with `options` before the path and `program_arguments`
/// after `--`.
fn run_program(source: &str, options: &[&str], program_arguments: &[&str]) -> ExitCode {
    let program = Program::new("run", source);
    let path = program.source();
    let mut arguments: Vec<&str> = vec!["run"];
    arguments.extend(options);
    arguments.push(&path);
    if !program_arguments.is_empty() {
        arguments.push("--");
        arguments.extend(program_arguments);
    }
    bni(&arguments)
}

const QUIET: &str = "FUNCTION Start() AS INTEGER\n    RETURN 0\nEND FUNCTION\n";
const ILL_TYPED: &str = "FUNCTION Start() AS VOID\n    LET x AS INT32 = \"text\"\nEND FUNCTION\n";
const UNUSED: &str =
    "FUNCTION Start() AS INTEGER\n    LET unused AS INT32 = 1\n    RETURN 0\nEND FUNCTION\n";

#[test]
fn no_arguments_help_version_and_protocols_answer_without_a_program() {
    assert_eq!(bni(&[]), ExitCode::from(TOOL_ERROR));
    assert_eq!(bni(&["--help"]), ExitCode::SUCCESS);
    assert_eq!(bni(&["-V"]), ExitCode::SUCCESS);
    assert_eq!(bni(&["lsp"]), ExitCode::SUCCESS);
    assert_eq!(
        bni(&["dap"]),
        ExitCode::from(TOOL_ERROR),
        "a failed protocol"
    );
}

#[test]
fn options_that_belong_to_another_command_are_tool_errors() {
    let program = Program::new("rules", QUIET);
    let path = program.source();
    let trace = program.path("trace.jsonl");
    for arguments in [
        vec!["run", "--format", "json", &path],
        vec!["run", "--sandbox", "--no-filesystem", &path],
        vec!["check", "--trace-events", &trace, &path],
        vec!["check", "--profile", "table", &path],
        vec!["run", "--no-such-option", &path],
    ] {
        assert_eq!(bni(&arguments), ExitCode::from(TOOL_ERROR), "{arguments:?}");
    }
}

#[test]
fn lex_check_and_run_each_answer_for_one_program() {
    let program = Program::new("commands", QUIET);
    let path = program.source();
    let tokens = program.path("tokens.txt");
    assert_eq!(bni(&["lex", "-o", &tokens, &path]), ExitCode::SUCCESS);
    assert!(std::fs::read_to_string(&tokens).unwrap().contains("Start"));
    assert_eq!(bni(&["check", &path]), ExitCode::SUCCESS);
    assert_eq!(bni(&["check", "--trace", &path]), ExitCode::SUCCESS);
    assert_eq!(bni(&["run", &path]), ExitCode::SUCCESS);
    assert_eq!(bni(&[&path]), ExitCode::SUCCESS, "run is the default");
    assert_eq!(bni(&["run", "--trace", "-v", &path]), ExitCode::SUCCESS);
    let absent = program.path("absent.bn");
    assert_eq!(bni(&["run", &absent]), ExitCode::from(TOOL_ERROR));
}

#[test]
fn the_exit_status_is_what_start_returns_or_a_stop_code() {
    let returns = "FUNCTION Start() AS INTEGER\n    RETURN 7\nEND FUNCTION\n";
    assert_eq!(run_program(returns, &[], &[]), ExitCode::from(7));
    let stops = "FUNCTION Start() AS VOID\n    STOP 9\nEND FUNCTION\n";
    assert_eq!(run_program(stops, &[], &[]), ExitCode::from(9));
}

#[test]
fn a_program_error_and_a_promoted_warning_are_language_errors() {
    assert_eq!(
        run_program(ILL_TYPED, &[], &[]),
        ExitCode::from(LANGUAGE_ERROR)
    );
    assert_eq!(run_program(UNUSED, &[], &[]), ExitCode::SUCCESS);
    assert_eq!(
        run_program(UNUSED, &["--warnings", "errors"], &[]),
        ExitCode::from(LANGUAGE_ERROR)
    );
    let traps = "FUNCTION Start() AS INTEGER\n    LET zero AS INTEGER = 0\n    RETURN 1 \\ zero\nEND FUNCTION\n";
    assert_eq!(run_program(traps, &[], &[]), ExitCode::from(LANGUAGE_ERROR));
}

#[test]
fn program_arguments_follow_the_source_path() {
    let source = "FUNCTION Start() AS INTEGER\n    IF LEN(HOST.Args) <> 3 THEN\n        RETURN 3\n    END IF\n    IF HOST.Args[1] <> \"alpha\" OR HOST.Args[2] <> \"beta\" THEN\n        RETURN 4\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(
        run_program(source, &[], &["alpha", "beta"]),
        ExitCode::SUCCESS
    );
}

#[test]
fn trace_events_and_the_profile_are_written_for_a_run() {
    let program = Program::new(
        "observe",
        "FUNCTION Twice(n AS INTEGER) AS INTEGER\n    RETURN n * 2\nEND FUNCTION\n\nFUNCTION Start() AS INTEGER\n    RETURN Twice(0)\nEND FUNCTION\n",
    );
    let path = program.source();
    let events = program.path("events.jsonl");
    assert_eq!(
        bni(&["run", "--trace-events", &events, &path]),
        ExitCode::SUCCESS
    );
    let text = std::fs::read_to_string(&events).expect("trace events written");
    assert!(text.contains("Twice"), "{text}");
    for format in ["table", "json"] {
        assert_eq!(
            bni(&["run", "--profile", format, &path]),
            ExitCode::SUCCESS,
            "{format}"
        );
    }
}

#[test]
fn clock_now_is_positive_and_the_timer_never_runs_backwards() {
    let source = "IMPORT HOST.Clock AS Clock\n\nFUNCTION Start() AS INTEGER\n    LET now AS TIMESTAMP = Clock.Now()\n    LET started AS INT64 = Clock.Timer()\n    LET later AS INT64 = Clock.Timer()\n    IF NOT (now > 0) THEN\n        RETURN 3\n    END IF\n    IF later < started THEN\n        RETURN 4\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(source, &[], &[]), ExitCode::SUCCESS);
}

#[test]
fn random_repeats_its_sequence_after_the_same_seed() {
    let source = "IMPORT HOST.Random AS R\n\nFUNCTION Start() AS INTEGER\n    LET unseeded AS FLOAT = R.Random()\n    IF unseeded < 0.0 OR unseeded >= 1.0 THEN\n        RETURN 3\n    END IF\n    R.Seed(42)\n    LET first AS FLOAT = R.Random()\n    LET second AS FLOAT = R.Random()\n    R.Seed(42)\n    IF R.Random() <> first THEN\n        RETURN 4\n    END IF\n    IF R.Random() <> second THEN\n        RETURN 5\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(source, &[], &[]), ExitCode::SUCCESS);
}

#[test]
fn env_reads_a_set_variable_and_reports_an_absent_one() {
    let source = "IMPORT HOST.Env AS Env\n\nFUNCTION Start() AS INTEGER\n    LET hasPath AS BOOLEAN OR Error = Env.Has(\"PATH\")\n    IF hasPath IS Error THEN\n        RETURN 2\n    ELSE\n        IF NOT hasPath THEN\n            RETURN 3\n        END IF\n    END IF\n    LET path AS STRING OR Error = Env.Get(\"PATH\")\n    IF path IS Error THEN\n        RETURN 4\n    END IF\n    IF LEN(path) = 0 THEN\n        RETURN 5\n    END IF\n    LET hasAbsent AS BOOLEAN OR Error = Env.Has(\"BN_DRIVER_TEST_NO_SUCH_VARIABLE\")\n    IF hasAbsent IS Error THEN\n        RETURN 9\n    ELSE\n        IF hasAbsent THEN\n            RETURN 6\n        END IF\n    END IF\n    LET absent AS STRING OR Error = Env.Get(\"BN_DRIVER_TEST_NO_SUCH_VARIABLE\")\n    IF absent IS STRING THEN\n        RETURN 7\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(source, &[], &[]), ExitCode::SUCCESS);
}

#[test]
fn config_reports_an_absent_key_an_invalid_key_and_a_denied_write() {
    let source = "IMPORT HOST.Config AS Config\n\nFUNCTION Start() AS INTEGER\n    LET missing AS STRING OR Error = Config.Get(\"bn.driver.test.absent\")\n    IF missing IS STRING THEN\n        RETURN 3\n    END IF\n    IF missing.Code <> Config.NOT_FOUND THEN\n        RETURN 4\n    END IF\n    LET invalid AS STRING OR Error = Config.Get(\"\")\n    IF invalid IS STRING THEN\n        RETURN 5\n    END IF\n    IF invalid.Code <> Config.INVALID_KEY THEN\n        RETURN 6\n    END IF\n    LET written AS VOID OR Error = Config.Set(\"bn.driver.test.key\", \"value\")\n    IF NOT (written IS Error) THEN\n        RETURN 7\n    END IF\n    IF written.Code <> Config.POLICY_DENIED THEN\n        RETURN 8\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(source, &[], &[]), ExitCode::SUCCESS);
}

#[test]
fn console_clears_and_beeps_and_has_no_size_off_a_terminal() {
    let clears = "IMPORT HOST.Console AS Console\n\nFUNCTION Start() AS INTEGER\n    Console.Cls()\n    Console.Beep()\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(clears, &[], &[]), ExitCode::SUCCESS);
    // `cargo test` runs without a terminal on its standard output.
    if !std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        for member in ["NumCols", "NumRows"] {
            let size = format!(
                "IMPORT HOST.Console AS Console\n\nFUNCTION Start() AS VOID\n    PRINT Console.{member}()\nEND FUNCTION\n"
            );
            assert_eq!(
                run_program(&size, &[], &[]),
                ExitCode::from(LANGUAGE_ERROR),
                "{member}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn exec_returns_the_child_status_and_reports_a_missing_program() {
    let source = "IMPORT HOST.Exec AS Exec\n\nFUNCTION Start() AS INTEGER\n    LET script AS STRING[2] = [\"-c\", \"echo out; echo err >&2; exit 3\"]\n    LET ran AS Exec.Result OR Error = Exec.Run(\"/bin/sh\", script)\n    IF ran IS Error THEN\n        RETURN 10\n    END IF\n    IF ran.ReturnCode <> 3 THEN\n        RETURN 11\n    END IF\n    IF LEN(ran.Stdout) <> 4 THEN\n        RETURN 12\n    END IF\n    IF LEN(ran.Stderr) <> 4 THEN\n        RETURN 13\n    END IF\n    LET none AS STRING[0]\n    LET missing AS Exec.Result OR Error = Exec.Run(\"bn-driver-test-no-such-program\", none)\n    IF NOT (missing IS Error) THEN\n        RETURN 14\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(run_program(source, &[], &[]), ExitCode::SUCCESS);
}

#[test]
fn eval_runs_a_snippet_in_text_and_json() {
    assert_eq!(
        bni(&["eval", "LET x AS INTEGER = 1 + 2"]),
        ExitCode::SUCCESS
    );
    assert_eq!(
        bni(&["eval", "--format", "json", "LET x AS INTEGER = 1 + 2"]),
        ExitCode::SUCCESS
    );
    assert_eq!(
        bni(&["eval", "--mode", "snippet", "LET y AS BOOLEAN = TRUE"]),
        ExitCode::SUCCESS
    );
}

#[test]
fn eval_promotes_a_complete_program_and_keeps_its_exit_status() {
    let program = "FUNCTION Start() AS INTEGER\n    RETURN 6\nEND FUNCTION\n";
    assert_eq!(bni(&["eval", program]), ExitCode::from(6));
    assert_eq!(
        bni(&["eval", "--mode", "program", program]),
        ExitCode::from(6)
    );
    assert_eq!(
        bni(&["eval", "--format", "json", program]),
        ExitCode::from(6)
    );
}

#[test]
fn eval_reports_a_program_error_by_exit_code_in_text_and_json() {
    let wrong = "LET x AS INT32 = \"text\"";
    assert_eq!(bni(&["eval", wrong]), ExitCode::from(LANGUAGE_ERROR));
    assert_eq!(
        bni(&["eval", "--format", "json", wrong]),
        ExitCode::from(LANGUAGE_ERROR)
    );
}

#[test]
fn eval_option_errors_are_tool_errors_in_text_and_json() {
    for arguments in [
        vec!["eval"],
        vec!["eval", "--mode", "loose", "PRINT 1"],
        vec!["eval", "--format", "json", "--mode", "loose", "PRINT 1"],
        vec!["eval", "--session", "PRINT 1"],
        vec!["eval", "--stdin", "--stdin"],
    ] {
        assert_eq!(bni(&arguments), ExitCode::from(TOOL_ERROR), "{arguments:?}");
    }
}
