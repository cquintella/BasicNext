// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bnr` session commands after expression turns: `:export` writes a program
//! that checks, previews read `_` in the session, `:doc` names real members.

#![allow(clippy::expect_used, clippy::panic, reason = "integration tests")]

use std::collections::BTreeMap;

use bnr::session::{ExecutionOutcome, ReplSession};

fn session() -> (ReplSession, bn_cli::options::Options) {
    let mut interpreter = bn_interpret_driver::options::InterpreterOptions::default();
    let options =
        bn_cli::options::parse_options(vec!["<repl>".to_string()].into_iter(), &mut interpreter)
            .expect("parse options");
    let session = ReplSession::new(&options, &interpreter).expect("session");
    (session, options)
}

fn ok(session: &mut ReplSession, options: &bn_cli::options::Options, source: &str) -> String {
    match session.execute(source, options) {
        ExecutionOutcome::Success { stdout, .. } => stdout,
        ExecutionOutcome::Failure { diagnostic, .. } => panic!("{source:?}: {diagnostic:?}"),
    }
}

#[test]
fn an_export_after_expression_turns_is_a_program() {
    let (mut session, options) = session();
    ok(&mut session, &options, "10 + 20");
    ok(&mut session, &options, "LET x AS INTEGER = 1");
    ok(&mut session, &options, "x + 1");
    let program = session.export_program();
    let directory = std::env::temp_dir().join(format!("bnr-export-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("directory");
    let path = directory.join("exported.bn");
    std::fs::write(&path, &program).expect("write");
    let prepared = bn_frontend::prepare::prepare(
        &path,
        &mut bn_frontend::frontend_session::FrontendSession::default(),
        &BTreeMap::new(),
        &[],
    );
    std::fs::remove_dir_all(&directory).expect("remove directory");
    assert!(
        prepared.is_ok(),
        "{program}\n{:?}",
        prepared
            .err()
            .map(bn_frontend::prepare::PrepareError::into_diagnostic)
    );
}

/// The shape a preview runs in: a block of the session that reads `_`.
#[test]
fn a_block_turn_reads_the_last_result() {
    let (mut session, options) = session();
    ok(&mut session, &options, "10 + 20");
    assert_eq!(
        ok(
            &mut session,
            &options,
            "IF TRUE THEN\n    PRINT _ + 1\nEND IF"
        ),
        "31\n"
    );
}

/// A session keeps its top-level `LET`s, not the name of a tested value: the
/// turn ends it, also when the rest of the turn could use it.
#[test]
fn the_name_of_a_tested_value_ends_with_its_turn() {
    let (mut session, options) = session();
    ok(
        &mut session,
        &options,
        "CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    \
         PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    \
         PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"ends\"\n    END FUNCTION\nEND CLASS\n\
         FUNCTION Make() AS Box OR NULL\n    RETURN NEW Box()\nEND FUNCTION",
    );
    assert_eq!(
        ok(
            &mut session,
            &options,
            "IF NOT (Make() IS Box AS box) THEN\n    STOP 1\nEND IF\nPRINT box.label"
        ),
        "b\nends\n"
    );
}

#[test]
fn doc_names_the_members_of_a_host_capability() {
    let (session, options) = session();
    assert!(!session.doc_symbol("HOST.FileSystem", &options).is_empty());
    assert!(
        session.doc_symbol("HOST.Fs", &options).is_empty(),
        "HOST.Fs is not a capability"
    );
}

/// `SESSION_REDEFINITION_IN_USE` help: each kind of holder is freed by its own
/// action, not always by defining a variable again.
mod redefinition_help {
    use super::{ExecutionOutcome, ReplSession, ok, session};

    const BOX_V1: &str = "CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";
    const BOX_V2: &str = "CLASS Box\n    PUBLIC size AS INTEGER = 1\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";

    /// The rendered refusal of the second `Box` definition.
    fn refusal(session: &mut ReplSession, options: &bn_cli::options::Options) -> String {
        match session.execute(BOX_V2, options) {
            ExecutionOutcome::Failure {
                diagnostic: Some(text),
                ..
            } => text,
            other => panic!("expected SESSION_REDEFINITION_IN_USE, got {other:?}"),
        }
    }

    #[test]
    fn a_variable_holder_is_defined_again_or_released() {
        let (mut session, options) = session();
        ok(&mut session, &options, BOX_V1);
        ok(&mut session, &options, "LET b AS Box = NEW Box()");
        let text = refusal(&mut session, &options);
        assert!(text.contains("SESSION_REDEFINITION_IN_USE"), "{text}");
        assert!(
            text.contains(
                "help: define the variable again or release it; then define the class again"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_underscore_holder_is_replaced_by_another_expression_turn() {
        let (mut session, options) = session();
        ok(&mut session, &options, BOX_V1);
        ok(&mut session, &options, "NEW Box()");
        let text = refusal(&mut session, &options);
        assert!(
            text.contains(
                "help: run another expression turn, which replaces `_`; then define the class again"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_static_field_holder_is_assigned_null() {
        let (mut session, options) = session();
        ok(&mut session, &options, BOX_V1);
        ok(
            &mut session,
            &options,
            "CLASS Holder\n    PUBLIC STATIC keep AS Box OR NULL = NULL\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS",
        );
        ok(&mut session, &options, "Holder.keep = NEW Box()");
        ok(&mut session, &options, "1");
        let text = refusal(&mut session, &options);
        assert!(
            text.contains("help: assign NULL to the STATIC field; then define the class again"),
            "{text}"
        );
    }
}
