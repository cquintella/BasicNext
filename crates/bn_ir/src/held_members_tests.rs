use super::*;
use crate::{BasicBlock, BlockId, FunctionKind, IntegerType, Span, SymbolId};
use bn_types::Dimension;

fn span() -> Span {
    Span::unknown()
}

fn vector(dimensions: &[Dimension]) -> Type {
    Type::Vector {
        element: Box::new(Type::Integer(IntegerType::Int32)),
        dimensions: dimensions.to_vec(),
    }
}

/// A function that stores an `INTEGER[2]` in a local of type `local`, and
/// returns it as `returned`.
fn module(local: &Type, returned: &Type) -> Module {
    let value = ValueId(0);
    let instructions = vec![
        Instruction::Default {
            destination: value,
            ty: vector(&[Dimension::Fixed(2)]),
            dimensions: Box::default(),
            dynamic_dimensions: Box::default(),
            span: span(),
        },
        Instruction::Store {
            symbol: SymbolId(0),
            value,
            previous: None,
            ty: local.clone(),
            span: span(),
        },
    ];
    Module {
        functions: vec![Function {
            name: "Make".into(),
            kind: FunctionKind::User,
            owner: None,
            asynchronous: false,
            parameters: Vec::new(),
            weak_symbols: std::collections::HashSet::default(),
            return_type: returned.clone(),
            entry: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                instructions,
                terminator: Terminator::Return { value: Some(value) },
            }],
            symbol_names: HashMap::new(),
            jumps: HashMap::new(),
            span: span(),
        }],
        ..Module::default()
    }
}

/// The alternatives that the function states its value is held in, in order.
fn stated(module: &Module) -> Vec<Type> {
    module.functions[0].blocks[0]
        .instructions
        .iter()
        .filter_map(|instruction| match instruction {
            Instruction::HoldMember { to, .. } => Some((**to).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn each_use_as_such_an_alternative_states_its_member_once() {
    use Dimension::{Computed, Fixed};
    let local = Type::Alternative(vec![vector(&[Fixed(2)]), vector(&[Computed])]);
    let returned = Type::Alternative(vec![vector(&[Fixed(2)]), vector(&[Fixed(3)])]);
    let mut module = module(&local, &returned);
    state_held_members(&mut module);
    assert_eq!(stated(&module), [local.clone(), returned.clone()]);
    // A module that is validated again states nothing twice.
    state_held_members(&mut module);
    assert_eq!(stated(&module), [local, returned]);
}

#[test]
fn a_member_that_the_elements_tell_is_not_stated() {
    let single = Type::Alternative(vec![vector(&[Dimension::Fixed(2)]), Type::Null]);
    let mut module = module(&single, &vector(&[Dimension::Fixed(2)]));
    state_held_members(&mut module);
    assert!(stated(&module).is_empty());
}
