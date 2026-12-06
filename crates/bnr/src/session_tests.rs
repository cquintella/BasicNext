// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The session engine of `bnr`: turns, `_`, redefinition, INPUT, the
//! inspection commands' data and the benchmark.

use std::io;

use bn_cli::options::{Options, parse_options};
use bn_interpret_driver::options::InterpreterOptions;

use super::{ExecutionOutcome, ReplSession};

pub(crate) fn session() -> (ReplSession, Options, InterpreterOptions) {
    let mut interpreter = InterpreterOptions::default();
    let options =
        parse_options(vec!["<repl>".to_owned()].into_iter(), &mut interpreter).expect("options");
    let session = ReplSession::new(&options, &interpreter).expect("session");
    (session, options, interpreter)
}

/// A turn that must succeed: its stdout, value, type and preview.
pub(crate) fn ok(
    session: &mut ReplSession,
    options: &Options,
    source: &str,
) -> (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Vec<String>,
) {
    match session.execute(source, options) {
        ExecutionOutcome::Success {
            stdout,
            result_value,
            result_type,
            structured_preview,
            notices,
        } => (
            stdout,
            result_value,
            result_type,
            structured_preview,
            notices,
        ),
        ExecutionOutcome::Failure { diagnostic, .. } => panic!("{source:?}: {diagnostic:?}"),
    }
}

/// A turn that must fail: its stdout and diagnostic.
fn failed(session: &mut ReplSession, options: &Options, source: &str) -> (String, String) {
    match session.execute(source, options) {
        ExecutionOutcome::Failure { stdout, diagnostic } => {
            (stdout, diagnostic.expect("a diagnostic"))
        }
        ExecutionOutcome::Success { .. } => panic!("{source:?} succeeded"),
    }
}

#[test]
fn an_expression_turn_gives_its_value_and_type_and_binds_underscore() {
    let (mut session, options, _) = session();
    let (stdout, value, ty, preview, notices) = ok(&mut session, &options, "1 + 2");
    assert_eq!(stdout, "");
    assert_eq!(value.as_deref(), Some("3"));
    assert_eq!(ty.as_deref(), Some("INT32"));
    assert_eq!(preview, None);
    assert!(notices.is_empty());
    let (_, value, _, _, _) = ok(&mut session, &options, "_ * 10");
    assert_eq!(value.as_deref(), Some("30"));
}

#[test]
fn a_statement_turn_prints_and_carries_its_bindings() {
    let (mut session, options, _) = session();
    let (stdout, value, ty, _, _) = ok(&mut session, &options, "LET x AS INTEGER = 4\nPRINT x\n");
    assert_eq!(stdout, "4\n");
    assert_eq!((value, ty), (None, None));
    let (stdout, _, _, _, _) = ok(&mut session, &options, "PRINT x * 2\n");
    assert_eq!(stdout, "8\n");
    let bindings = session.bindings();
    let x = bindings
        .iter()
        .find(|b| b.name == "x")
        .expect("x is carried");
    assert_eq!(
        (x.type_name.as_str(), x.status.as_str()),
        ("INT32", "ALIVE")
    );
}

#[test]
fn a_failing_turn_reports_its_diagnostic_and_keeps_the_session() {
    let (mut session, options, _) = session();
    let (_, diagnostic) = failed(&mut session, &options, "PRINT nope\n");
    assert!(diagnostic.contains("NAME_NOT_FOUND"), "{diagnostic}");
    let (stdout, diagnostic) = failed(
        &mut session,
        &options,
        "PRINT \"before\"\nLET v AS INTEGER[1] = [1]\nPRINT v[5]\n",
    );
    assert_eq!(stdout, "before\n");
    assert!(!diagnostic.is_empty());
    let (_, value, _, _, _) = ok(&mut session, &options, "40 + 2");
    assert_eq!(value.as_deref(), Some("42"));
}

#[test]
fn redefining_a_struct_releases_the_variable_that_holds_it_with_a_notice() {
    let (mut session, options, _) = session();
    ok(
        &mut session,
        &options,
        "STRUCT P\n    A AS INTEGER = 0\nEND STRUCT\n",
    );
    ok(&mut session, &options, "LET p AS P\n");
    let (_, _, _, _, notices) = ok(
        &mut session,
        &options,
        "STRUCT P\n    B AS STRING = \"\"\nEND STRUCT\n",
    );
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains('p'), "{notices:?}");
    assert!(session.bindings().iter().all(|b| b.name != "p"));
}

#[test]
fn redefining_a_class_in_use_is_refused_with_its_diagnostic() {
    let (mut session, options, _) = session();
    let class = "CLASS C\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n";
    ok(&mut session, &options, class);
    ok(&mut session, &options, "LET c AS C = NEW C()\n");
    let (_, diagnostic) = failed(&mut session, &options, class);
    assert!(
        diagnostic.contains("SESSION_REDEFINITION_IN_USE"),
        "{diagnostic}"
    );
    assert!(session.arc_inspection().live_instances >= 1);
}

#[test]
fn input_reads_the_terminal_in_live_mode_and_gets_eof_otherwise() {
    let (mut session, options, _) = session();
    let program = "PRINT INPUT()\nPRINT INPUT()\nPRINT INPUT()\n";
    let mut echoed = Vec::new();
    let outcome = session.execute_from(
        program,
        &options,
        Some((io::Cursor::new("first\nsecond\n"), &mut echoed)),
    );
    let ExecutionOutcome::Success { stdout, .. } = outcome else {
        panic!("the turn ran");
    };
    assert_eq!(stdout, "first\nsecond\nEOF\n");
    assert_eq!(String::from_utf8(echoed).expect("utf-8"), stdout);
    assert!(!session.is_live());
    let (stdout, _, _, _, _) = ok(&mut session, &options, "PRINT INPUT()\n");
    assert_eq!(stdout, "EOF\n");
    session.set_live(true);
    assert!(session.is_live());
}

#[test]
fn a_vector_struct_and_object_get_a_structured_preview() {
    let (mut session, options, _) = session();
    let (_, _, ty, preview, _) = ok(&mut session, &options, "[1, 2, 3]");
    assert_eq!(preview.as_deref(), Some("[1, 2, 3]"));
    assert_eq!(ty.as_deref(), Some("INT32[3]"));
    ok(
        &mut session,
        &options,
        "STRUCT Json\n    A AS INTEGER = 7\nEND STRUCT\n",
    );
    ok(&mut session, &options, "LET j AS Json\n");
    // A user type named like a preview type gets the structure preview: the
    // value's own shape is chosen before the type name.
    let (_, _, _, preview, _) = ok(&mut session, &options, "j");
    assert_eq!(preview.as_deref(), Some("Json { 7 }"));
    ok(
        &mut session,
        &options,
        "CLASS DataFrame\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
    );
    ok(
        &mut session,
        &options,
        "LET d AS DataFrame = NEW DataFrame()\n",
    );
    let (_, _, _, preview, _) = ok(&mut session, &options, "d");
    let preview = preview.expect("an object preview");
    assert!(preview.starts_with("DataFrame (instance #"), "{preview}");
}

#[test]
fn type_of_names_an_expression_type_and_void_for_a_statement() {
    let (mut session, options, _) = session();
    ok(&mut session, &options, "LET s AS STRING = \"a\"\n");
    assert_eq!(
        session.type_of("s + \"b\"", &options).as_deref(),
        Ok("STRING")
    );
    assert_eq!(
        session.type_of("PRINT 1\n", &options).as_deref(),
        Ok("VOID")
    );
    let error = session
        .type_of("missing + 1", &options)
        .expect_err("unknown name");
    assert!(error.contains("NAME_NOT_FOUND"), "{error}");
}

#[test]
fn reset_forgets_every_binding() {
    let (mut session, options, interpreter) = session();
    ok(&mut session, &options, "LET x AS INTEGER = 1\n");
    assert!(!session.bindings().is_empty());
    session.reset(&options, &interpreter).expect("reset");
    assert!(session.bindings().is_empty());
    let (_, diagnostic) = failed(&mut session, &options, "PRINT x\n");
    assert!(diagnostic.contains("NAME_NOT_FOUND"), "{diagnostic}");
}

#[test]
fn ir_and_cfg_show_the_session_or_a_turn() {
    let (mut session, options, _) = session();
    ok(&mut session, &options, "LET x AS INTEGER = 5\n");
    assert!(!session.ir_of("").is_empty());
    assert!(!session.ir_of("PRINT 1\n").is_empty());
    assert_eq!(session.ir_of("PRINT (\n"), "");
    let cfg = session.cfg_of("PRINT 1\n");
    assert!(cfg.starts_with("  block #"), "{cfg}");
    assert!(cfg.contains("    -> "), "{cfg}");
    assert_eq!(session.cfg_of("PRINT (\n"), "");
    assert!(session.export_program().contains("LET x AS INTEGER = 5"));
}

#[test]
fn bench_runs_the_expression_and_reports_ordered_times() {
    let (mut session, options, _) = session();
    let stats = session.bench("1 + 1", 9, &options).expect("bench");
    assert_eq!(stats.iterations, 9);
    assert!(stats.min_us <= stats.median_us);
    assert_eq!(stats.alloc_delta, 0);
    let empty = session.bench("1 + 1", 0, &options).expect("bench");
    assert_eq!((empty.min_us, empty.median_us, empty.mean_us), (0, 0, 0));
    let error = session
        .bench("nope", 3, &options)
        .expect_err("unknown name");
    assert!(error.contains("NAME_NOT_FOUND"), "{error}");
}

#[test]
fn completion_offers_keywords_and_carried_names() {
    let (mut session, options, _) = session();
    ok(&mut session, &options, "LET printer AS INTEGER = 1\n");
    let candidates = session.complete_candidates("PRI", &options);
    assert!(candidates.contains(&"PRINT".to_owned()), "{candidates:?}");
    assert_eq!(
        session.complete_candidates("pri", &options),
        vec!["printer".to_owned()]
    );
}

#[test]
fn doc_lists_host_members_and_nothing_for_an_unknown_symbol() {
    let (session, options, _) = session();
    assert!(!session.doc_symbol("HOST.Exec", &options).is_empty());
    assert!(
        session
            .doc_symbol("NoSuchModuleAnywhere", &options)
            .is_empty()
    );
}

#[test]
fn classify_tells_an_incomplete_turn_from_a_complete_one() {
    let (session, _, _) = session();
    assert!(matches!(
        session.classify("IF TRUE THEN\n"),
        bn_frontend::SubmissionCompleteness::Incomplete { .. }
    ));
    assert!(matches!(
        session.classify("PRINT 1\n"),
        bn_frontend::SubmissionCompleteness::Complete { .. }
    ));
    let token = session.cancel_token();
    assert!(!token.load(std::sync::atomic::Ordering::Acquire));
}
