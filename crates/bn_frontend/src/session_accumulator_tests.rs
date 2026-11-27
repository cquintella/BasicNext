// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests of the interactive session accumulator.

use super::{SessionAccumulator, SubmissionKind};

/// An expression turn is typed by analysis alone and lowered once: the probe
/// that finds its type does not build IR.
#[test]
fn an_expression_turn_is_prepared_once() {
    let mut session = SessionAccumulator::new();
    let prepared = session
        .compile_submission("1 + 2")
        .expect("expression turn");
    assert!(matches!(prepared.kind, SubmissionKind::Expression));
    assert!(prepared.result_expression.is_some());
    assert_eq!(session.frontend_session.lowering_count(), 1);
}

/// A statement turn is lowered once too.
#[test]
fn a_statement_turn_is_prepared_once() {
    let mut session = SessionAccumulator::new();
    session
        .compile_submission("PRINT 1")
        .expect("statement turn");
    assert_eq!(session.frontend_session.lowering_count(), 1);
}
