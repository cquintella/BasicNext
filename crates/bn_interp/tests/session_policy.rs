// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! An interactive turn installs its session's policy into the process
//! policy of `bn_rt`. The policy is one value per process, so this check
//! has a test binary of its own: no other test can install a policy
//! between the turn and the check.

#![allow(clippy::expect_used, reason = "integration test")]

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use bn_interp::HostEnv;
use bn_interp::session::InteractiveSession;
use bn_ir::{BasicBlock, BlockId, Function, FunctionKind, Module, Terminator};
use bn_rt::policy::{POLICY_FILESYSTEM, Policy, allows, install};
use bn_source::{Position, Revision, SourceId, Span};
use bn_types::Type;

fn span() -> Span {
    let position = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}

#[test]
fn a_turn_installs_its_session_policy() {
    install(&Policy::unrestricted());
    assert!(allows(POLICY_FILESYSTEM));
    let start = Function {
        name: "Start".to_string(),
        kind: FunctionKind::Entry,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: HashMap::new(),
        span: span(),
    };
    let module = bn_ir::validate_module(Module {
        functions: vec![start],
        ..Module::default()
    })
    .expect("valid IR module");
    let mut session = InteractiveSession::new(HostEnv::sandbox(Vec::new()).without_filesystem());
    let (mut input, mut output) = (Cursor::new(Vec::new()), Vec::new());
    session
        .execute_submission(&module, &HashMap::new(), &mut input, &mut output)
        .expect("empty turn");
    assert!(
        !allows(POLICY_FILESYSTEM),
        "the session's policy is installed"
    );
    install(&Policy::unrestricted());
}
