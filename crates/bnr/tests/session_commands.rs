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

#[test]
fn doc_names_the_members_of_a_host_capability() {
    let (session, options) = session();
    assert!(!session.doc_symbol("HOST.FileSystem", &options).is_empty());
    assert!(
        session.doc_symbol("HOST.Fs", &options).is_empty(),
        "HOST.Fs is not a capability"
    );
}
