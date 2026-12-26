// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Definite assignment by dominance: a value is usable where its defining
// block dominates the use, and a Phi takes a value defined on its edge.

use std::collections::HashSet;

use bn_source::{Position, Revision, SourceId, Span};
use bn_types::{IntegerType, Type};

use super::Dominators;
use crate::{
    BasicBlock, BlockId, Constant, Function, FunctionKind, Instruction, Module, Terminator, ValueId,
};

fn span() -> Span {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    Span::new(position, position)
}

fn int() -> Type {
    Type::Integer(IntegerType::Int32)
}

fn constant(value: u32, ty: Type, literal: Constant) -> Instruction {
    Instruction::Constant {
        destination: ValueId(value),
        value: literal,
        ty,
        span: span(),
    }
}

fn number(value: u32) -> Instruction {
    constant(value, int(), Constant::Integer("1".into()))
}

fn block(id: u32, instructions: Vec<Instruction>, terminator: Terminator) -> BasicBlock {
    BasicBlock {
        id: BlockId(id),
        instructions,
        terminator,
    }
}

fn validate(blocks: Vec<BasicBlock>) -> Result<(), bn_diag::Diagnostic> {
    let function = Function {
        name: "F".into(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: int(),
        entry: BlockId(0),
        blocks,
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span: span(),
    };
    super::super::validate(&Module {
        functions: vec![function],
        ..Module::default()
    })
}

/// b0 defines %0 (the condition) and branches to b1 and b2, which join in b3.
fn diamond(
    b1: Vec<Instruction>,
    b2: Vec<Instruction>,
    b3: Vec<Instruction>,
    ret: u32,
) -> Vec<BasicBlock> {
    vec![
        block(
            0,
            vec![constant(0, Type::Boolean, Constant::Boolean(true))],
            Terminator::Branch {
                condition: ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        ),
        block(1, b1, Terminator::Jump { target: BlockId(3) }),
        block(2, b2, Terminator::Jump { target: BlockId(3) }),
        block(
            3,
            b3,
            Terminator::Return {
                value: Some(ValueId(ret)),
            },
        ),
    ]
}

#[test]
fn a_value_of_one_branch_is_not_defined_after_the_join() {
    let result = validate(diamond(vec![number(1)], Vec::new(), Vec::new(), 1));
    let message = result.expect_err("must be invalid IR").message.to_string();
    assert!(
        message.contains("terminator value is not defined"),
        "{message}"
    );
}

#[test]
fn a_phi_joins_a_value_from_each_branch() {
    let phi = Instruction::Phi {
        destination: ValueId(3),
        incoming: vec![(BlockId(1), ValueId(1)), (BlockId(2), ValueId(2))],
        ty: int(),
        span: span(),
    };
    validate(diamond(vec![number(1)], vec![number(2)], vec![phi], 3)).expect("valid IR");
}

#[test]
fn a_phi_cannot_take_a_value_of_the_other_branch() {
    let phi = Instruction::Phi {
        destination: ValueId(3),
        incoming: vec![(BlockId(1), ValueId(2)), (BlockId(2), ValueId(2))],
        ty: int(),
        span: span(),
    };
    let result = validate(diamond(vec![number(1)], vec![number(2)], vec![phi], 3));
    let message = result.expect_err("must be invalid IR").message.to_string();
    assert!(
        message.contains("invalid incoming predecessor"),
        "{message}"
    );
}

#[test]
fn a_value_defined_before_the_branch_is_defined_after_the_join() {
    let mut blocks = diamond(Vec::new(), Vec::new(), Vec::new(), 9);
    blocks[0].instructions.push(number(9));
    validate(blocks).expect("valid IR");
}

#[test]
fn a_value_defined_in_a_loop_body_is_not_defined_at_the_loop_header() {
    // b0 -> b1 (header) -> b2 (body) -> b1; b1 -> b3 returns %2 of the body.
    let blocks = vec![
        block(
            0,
            vec![constant(0, Type::Boolean, Constant::Boolean(true))],
            Terminator::Jump { target: BlockId(1) },
        ),
        block(
            1,
            Vec::new(),
            Terminator::Branch {
                condition: ValueId(0),
                then_block: BlockId(2),
                else_block: BlockId(3),
            },
        ),
        block(2, vec![number(2)], Terminator::Jump { target: BlockId(1) }),
        block(
            3,
            Vec::new(),
            Terminator::Return {
                value: Some(ValueId(2)),
            },
        ),
    ];
    let message = validate(blocks)
        .expect_err("must be invalid IR")
        .message
        .to_string();
    assert!(
        message.contains("terminator value is not defined"),
        "{message}"
    );
}

#[test]
fn the_dominator_tree_of_a_diamond_with_an_unreachable_block() {
    // 0 -> 1, 2; 1 -> 3; 2 -> 3; 4 -> 3 (4 unreachable).
    let successors = vec![vec![1, 2], vec![3], vec![3], vec![], vec![3]];
    let predecessors = vec![vec![], vec![0], vec![0], vec![1, 2, 4], vec![]];
    let reachable = vec![true, true, true, true, false];
    let tree = Dominators::new(0, &successors, &predecessors, &reachable);
    assert!(tree.dominates(0, 3));
    assert!(tree.dominates(3, 3));
    assert!(!tree.dominates(1, 3));
    assert!(!tree.dominates(2, 3));
    assert!(!tree.dominates(4, 3));
    assert!(!tree.dominates(0, 4));
}
