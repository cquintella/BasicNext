use super::super::validate_ownership;
use crate::{
    BasicBlock, BlockId, Function, FunctionKind, Instruction, IntegerType, MemberRef, Module, Span,
    StaticRef, SymbolId, Terminator, ValueId,
};
use bn_types::{Dimension, Type};

fn span() -> Span {
    Span::unknown()
}

fn vector(element: Type) -> Type {
    Type::Vector {
        element: Box::new(element),
        dimensions: vec![Dimension::Fixed(2)],
    }
}

/// What the lowering may return: each is stored inside its place.
fn inline_types() -> Vec<Type> {
    let integers = vector(Type::Integer(IntegerType::Int32));
    vec![
        integers.clone(),
        vector(Type::String),
        vector(Type::Named("Box".into())),
        Type::Named("Bag".into()),
        Type::Alternative(vec![integers, Type::Null]),
        Type::Alternative(vec![Type::Named("Bag".into()), Type::String]),
    ]
}

fn function(
    kind: FunctionKind,
    owner: Option<&str>,
    return_type: Type,
    blocks: Vec<BasicBlock>,
) -> Function {
    Function {
        name: "Make".into(),
        kind,
        owner: owner.map(str::to_owned),
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: std::collections::HashSet::default(),
        return_type,
        entry: BlockId(0),
        blocks,
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span: span(),
    }
}

fn block(id: u32, instructions: Vec<Instruction>, terminator: Terminator) -> BasicBlock {
    BasicBlock {
        id: BlockId(id),
        instructions,
        terminator,
    }
}

fn returns(value: u32) -> Terminator {
    Terminator::Return {
        value: Some(ValueId(value)),
    }
}

/// A module with class `Box`, `STRUCT Bag`, and a function made of `blocks`.
fn module(ty: &Type, blocks: Vec<BasicBlock>) -> Module {
    let empty = || vec![block(0, Vec::new(), Terminator::Return { value: None })];
    let void = || Type::Named("VOID".into());
    Module {
        functions: vec![
            function(FunctionKind::FieldInit, Some("Box"), void(), empty()),
            function(FunctionKind::Default, Some("Bag"), void(), empty()),
            function(FunctionKind::User, None, ty.clone(), blocks),
        ],
        ..Module::default()
    }
}

fn message(ty: &Type, blocks: Vec<BasicBlock>) -> Option<String> {
    validate_ownership(&module(ty, blocks))
        .err()
        .map(|error| error.message.to_string())
}

fn allocate(destination: u32) -> Instruction {
    Instruction::Allocate {
        destination: ValueId(destination),
        type_name: "Box".into(),
        arguments: Vec::new().into(),
        ty: Type::Named("Box".into()),
        span: span(),
    }
}

fn field(destination: u32, object: u32, ty: &Type) -> Instruction {
    Instruction::Member {
        destination: ValueId(destination),
        object: ValueId(object),
        member: Box::new(MemberRef {
            name: "v".into(),
            owner: "Box".into(),
            field: None,
        }),
        ty: ty.clone(),
        span: span(),
    }
}

fn retain(destination: u32, value: u32, ty: &Type) -> Instruction {
    Instruction::Retain {
        destination: ValueId(destination),
        value: ValueId(value),
        ty: ty.clone(),
        span: span(),
    }
}

fn copy(destination: u32, source: u32, ty: &Type) -> Instruction {
    Instruction::Copy {
        destination: ValueId(destination),
        source: ValueId(source),
        ty: ty.clone(),
        span: span(),
    }
}

fn release(value: u32) -> Instruction {
    Instruction::Release {
        value: ValueId(value),
        destructor: None,
        span: span(),
    }
}

/// Whether a value of `ty` counts references, so that a return owns them.
fn counted(ty: &Type) -> bool {
    *ty != inline_types()[0] && *ty != inline_types()[4]
}

/// `read` gives value 1 from the object in value 0, which then ends.
fn after_the_end(ty: &Type, read: Instruction, copied: bool) -> Option<String> {
    let mut body = vec![allocate(0), read];
    let mut last = 1;
    if counted(ty) {
        last = 2;
        body.push(retain(2, 1, ty));
    }
    if copied {
        body.push(copy(3, last, ty));
        last = 3;
    }
    body.push(release(0));
    message(ty, vec![block(0, body, returns(last))])
}

fn load_static(destination: u32, ty: &Type) -> Instruction {
    Instruction::LoadStatic {
        destination: ValueId(destination),
        target: Box::new(StaticRef {
            class: "Box".into(),
            field: "s".into(),
        }),
        ty: ty.clone(),
        span: span(),
    }
}

fn ended() -> &'static str {
    bn_catalog::text("frontend", "ir.returned_storage_ended")
}

#[test]
fn a_returned_vector_of_an_ended_object_is_refused() {
    for ty in inline_types() {
        assert_eq!(
            after_the_end(&ty, field(1, 0, &ty), false).as_deref(),
            Some(ended()),
            "{ty:?}"
        );
        assert_eq!(
            after_the_end(&ty, load_static(1, &ty), false).as_deref(),
            Some(ended()),
            "STATIC {ty:?}"
        );
    }
}

#[test]
fn a_returned_vector_copied_before_the_end_is_valid() {
    for ty in inline_types() {
        assert_eq!(after_the_end(&ty, field(1, 0, &ty), true), None, "{ty:?}");
        assert_eq!(
            after_the_end(&ty, load_static(1, &ty), true),
            None,
            "{ty:?}"
        );
    }
}

/// `RETURN SELF.v` in a method that ends no object of its own.
#[test]
fn a_returned_vector_of_an_object_that_stays_is_valid() {
    let ty = inline_types().remove(0);
    let load = Instruction::Load {
        destination: ValueId(0),
        symbol: SymbolId(0),
        ty: Type::Named("Box".into()),
        span: span(),
    };
    let text = Instruction::Input {
        destination: ValueId(2),
        prompt: None,
        ty: Type::String,
        span: span(),
    };
    let body = vec![load, field(1, 0, &ty), text, release(2)];
    assert_eq!(message(&ty, vec![block(0, body, returns(1))]), None);
}

/// A row of a field, and a field of a `STRUCT` in a field.
#[test]
fn a_returned_vector_inside_what_was_read_is_refused() {
    let ty = inline_types().remove(0);
    let rows = Type::Vector {
        element: Box::new(Type::Integer(IntegerType::Int32)),
        dimensions: vec![Dimension::Fixed(3), Dimension::Fixed(2)],
    };
    let zero = Instruction::Constant {
        destination: ValueId(4),
        value: crate::Constant::Integer("0".into()),
        ty: Type::Integer(IntegerType::Int32),
        span: span(),
    };
    let row = Instruction::Index {
        destination: ValueId(2),
        object: ValueId(1),
        index: ValueId(4),
        ty: ty.clone(),
        span: span(),
    };
    let body = vec![allocate(0), zero, field(1, 0, &rows), row, release(0)];
    assert_eq!(
        message(&ty, vec![block(0, body, returns(2))]).as_deref(),
        Some(ended())
    );
    let bag = Type::Named("Bag".into());
    let body = vec![allocate(0), field(1, 0, &bag), field(2, 1, &ty), release(0)];
    assert_eq!(
        message(&ty, vec![block(0, body, returns(2))]).as_deref(),
        Some(ended())
    );
}

/// The object ends on one of the two paths that join before the return.
#[test]
fn a_returned_vector_is_refused_when_one_path_ends_its_object() {
    let ty = inline_types().remove(0);
    let condition = Instruction::Constant {
        destination: ValueId(2),
        value: crate::Constant::Boolean(true),
        ty: Type::Boolean,
        span: span(),
    };
    let load = Instruction::Load {
        destination: ValueId(0),
        symbol: SymbolId(0),
        ty: Type::Named("Box".into()),
        span: span(),
    };
    let blocks = |ending: Vec<Instruction>| {
        vec![
            block(
                0,
                vec![load.clone(), field(1, 0, &ty), condition.clone()],
                Terminator::Branch {
                    condition: ValueId(2),
                    then_block: BlockId(1),
                    else_block: BlockId(2),
                },
            ),
            block(1, ending, Terminator::Jump { target: BlockId(3) }),
            block(2, Vec::new(), Terminator::Jump { target: BlockId(3) }),
            block(3, Vec::new(), returns(1)),
        ]
    };
    assert_eq!(message(&ty, blocks(Vec::new())), None);
    assert_eq!(
        message(&ty, blocks(vec![allocate(3), release(3)])).as_deref(),
        Some(ended())
    );
}
