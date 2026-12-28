// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};

use bn_source::{Position, Revision, SourceId, Span};
use bn_types::{IntegerType, Type};

use super::validate_parameters;
use crate::{
    BasicBlock, BlockId, Function, FunctionKind, Instruction, Module, Parameter, SymbolId,
    Terminator, ValueId,
};

const INTEGER: Type = Type::Integer(IntegerType::Int32);
const INT64: Type = Type::Integer(IntegerType::Int64);

fn accepts(declared: Type, use_of: impl Fn(SymbolId, Span) -> Instruction) -> bool {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    let span = Span::new(position, position);
    let function = Function {
        name: "Show".into(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: vec![Parameter {
            symbol: SymbolId(0),
            ty: declared,
        }],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![use_of(SymbolId(0), span)],
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: HashMap::new(),
        jumps: HashMap::new(),
        span,
    };
    let module = Module {
        functions: vec![function],
        ..Module::default()
    };
    validate_parameters(&module).is_ok()
}

fn reads(declared: &Type, ty: &Type) -> bool {
    accepts(declared.clone(), |symbol, span| Instruction::Load {
        destination: ValueId(0),
        symbol,
        ty: ty.clone(),
        span,
    })
}

#[test]
fn a_parameter_is_read_as_its_type_or_as_a_part_of_it() {
    let either = Type::Alternative(vec![INTEGER, INT64, Type::Null]);
    assert!(reads(&INTEGER, &INTEGER));
    assert!(!reads(&INTEGER, &INT64));
    assert!(reads(&either, &either));
    assert!(reads(&either, &INT64));
    assert!(reads(&either, &Type::Alternative(vec![INTEGER, INT64])));
    assert!(!reads(&either, &Type::String));
    assert!(!reads(
        &either,
        &Type::Alternative(vec![INTEGER, Type::String])
    ));
    let animal = Type::Named("Animal".into());
    assert!(reads(&animal, &Type::Named("Dog".into())));
    assert!(!reads(&animal, &INTEGER));
}

#[test]
fn a_parameter_is_written_with_its_declared_type() {
    let either = Type::Alternative(vec![INTEGER, INT64]);
    let writes = |ty: &Type| {
        accepts(either.clone(), |symbol, span| Instruction::Store {
            previous: None,
            symbol,
            value: ValueId(0),
            ty: ty.clone(),
            span,
        })
    };
    assert!(writes(&either));
    assert!(!writes(&INTEGER));
}
