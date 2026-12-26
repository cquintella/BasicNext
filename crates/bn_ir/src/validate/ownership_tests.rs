use bn_source::{Position, Span};
use bn_types::Type;

use super::{BTreeSet, HashMap, State, VecDeque, merge, validate_ownership};
use crate::{
    BasicBlock, BlockId, Function, FunctionKind, Instruction, Module, SymbolId, Terminator, ValueId,
};

fn span() -> Span {
    let position = Position {
        source_id: Position::UNKNOWN_SOURCE,
        revision: Position::UNKNOWN_REVISION,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span::new(position, position)
}

fn function(kind: FunctionKind, owner: Option<&str>, blocks: Vec<BasicBlock>) -> Function {
    Function {
        name: owner.map_or_else(|| "Start".into(), |owner| format!("{owner}.$fields")),
        kind,
        owner: owner.map(str::to_owned),
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: std::collections::HashSet::default(),
        return_type: Type::Named("VOID".into()),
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

/// A module with class `Box` and an entry made of `blocks`.
fn module(blocks: Vec<BasicBlock>) -> Module {
    let fields = block(0, Vec::new(), Terminator::Return { value: None });
    Module {
        functions: vec![
            function(FunctionKind::FieldInit, Some("Box"), vec![fields]),
            function(FunctionKind::Entry, None, blocks),
        ],
        ..Module::default()
    }
}

fn boxed() -> Type {
    Type::Named("Box".into())
}

fn allocate(destination: u32) -> Instruction {
    Instruction::Allocate {
        destination: ValueId(destination),
        type_name: "Box".into(),
        arguments: Vec::new().into(),
        ty: boxed(),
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

fn store(value: u32, previous: Option<u32>) -> Instruction {
    Instruction::Store {
        symbol: SymbolId(0),
        value: ValueId(value),
        previous: previous.map(ValueId),
        ty: boxed(),
        span: span(),
    }
}

fn take(destination: u32) -> Instruction {
    Instruction::Take {
        destination: ValueId(destination),
        symbol: SymbolId(0),
        ty: boxed(),
        span: span(),
    }
}

fn load(destination: u32) -> Instruction {
    Instruction::Load {
        destination: ValueId(destination),
        symbol: SymbolId(0),
        ty: boxed(),
        span: span(),
    }
}

fn returns() -> Terminator {
    Terminator::Return { value: None }
}

fn rejected(instructions: Vec<Instruction>) -> String {
    validate_ownership(&module(vec![block(0, instructions, returns())]))
        .expect_err("unbalanced ownership is invalid IR")
        .message
        .to_string()
}

#[test]
fn a_new_object_stored_replaced_and_taken_is_balanced() {
    let entry = vec![
        allocate(0),
        store(0, None),
        allocate(1),
        store(1, Some(2)),
        release(2),
        take(3),
        release(3),
    ];
    validate_ownership(&module(vec![block(0, entry, returns())])).expect("balanced");
}

#[test]
fn a_retained_borrow_may_be_stored() {
    let entry = vec![
        allocate(0),
        store(0, None),
        load(1),
        Instruction::Retain {
            destination: ValueId(2),
            value: ValueId(1),
            ty: boxed(),
            span: span(),
        },
        store(2, Some(3)),
        release(3),
        take(4),
        release(4),
    ];
    validate_ownership(&module(vec![block(0, entry, returns())])).expect("balanced");
}

#[test]
fn an_owned_value_that_is_never_consumed_is_a_leak() {
    assert!(rejected(vec![allocate(0)]).contains("never consumed"));
}

#[test]
fn an_owned_value_cannot_be_released_twice() {
    assert!(
        rejected(vec![allocate(0), release(0), release(0)]).contains("used after it was consumed")
    );
}

#[test]
fn a_borrowed_value_is_never_consumed() {
    let message = rejected(vec![allocate(0), store(0, None), load(1), release(1)]);
    assert!(message.contains("must be owned"), "{message}");
}

#[test]
fn a_borrowed_value_must_be_retained_before_it_is_stored() {
    let message = rejected(vec![
        allocate(0),
        store(0, None),
        load(1),
        store(1, Some(2)),
        release(2),
    ]);
    assert!(message.contains("must be owned"), "{message}");
}

#[test]
fn nothing_reads_a_consumed_value() {
    let print = Instruction::Print {
        values: vec![ValueId(0)],
        stream: crate::OutputStream::Standard,
        span: span(),
    };
    assert!(rejected(vec![allocate(0), release(0), print]).contains("used after it was consumed"));
}

#[test]
fn paths_that_join_must_hold_the_same_owned_values() {
    let condition = Instruction::Constant {
        destination: ValueId(1),
        value: crate::Constant::Boolean(true),
        ty: Type::Boolean,
        span: span(),
    };
    let blocks = vec![
        block(
            0,
            vec![allocate(0), condition],
            Terminator::Branch {
                condition: ValueId(1),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        ),
        block(1, vec![release(0)], Terminator::Jump { target: BlockId(3) }),
        block(2, Vec::new(), Terminator::Jump { target: BlockId(3) }),
        block(3, Vec::new(), returns()),
    ];
    let error = validate_ownership(&module(blocks)).expect_err("one path leaks");
    assert!(
        error.message.contains("different owned values"),
        "{}",
        error.message
    );
}

#[test]
fn a_stop_may_end_the_process_with_owned_values() {
    let code = Instruction::Constant {
        destination: ValueId(1),
        value: crate::Constant::Integer("0".into()),
        ty: Type::Integer(bn_types::IntegerType::Int32),
        span: span(),
    };
    let blocks = vec![block(
        0,
        vec![allocate(0), code],
        Terminator::Stop { code: ValueId(1) },
    )];
    validate_ownership(&module(blocks)).expect("STOP ends the process");
}

#[test]
fn core_ir_1_changed_join_state_reschedules_the_block_once() {
    let function = function(
        FunctionKind::Entry,
        None,
        vec![block(0, Vec::new(), returns())],
    );
    let mut entries = HashMap::from([(0, State::default())]);
    let mut pending = VecDeque::new();
    let incoming = State {
        consumed: BTreeSet::from([1]),
        ..State::default()
    };

    merge(&mut entries, &mut pending, Some(0), &incoming, &function).unwrap();
    merge(&mut entries, &mut pending, Some(0), &incoming, &function).unwrap();

    assert_eq!(entries[&0].consumed, incoming.consumed);
    assert_eq!(pending, VecDeque::from([0]));
}

#[test]
fn core_ir_1_loop_can_define_fresh_owned_values_on_each_iteration() {
    let blocks = vec![
        block(0, Vec::new(), Terminator::Jump { target: BlockId(1) }),
        block(
            1,
            vec![allocate(0), release(0)],
            Terminator::Jump { target: BlockId(1) },
        ),
    ];
    validate_ownership(&module(blocks)).expect("each iteration owns a fresh value");
}

#[test]
fn core_weak_1_rejects_empty_weak_static_metadata() {
    let mut m = module(vec![block(0, Vec::new(), returns())]);
    m.weak_statics.insert((String::new(), "Watch".into()));
    let error = crate::validate(&m).expect_err("empty weak static class must fail");
    assert!(error.message.contains("weak static"), "{}", error.message);

    m.weak_statics.clear();
    m.weak_statics.insert(("Box".into(), String::new()));
    let error = crate::validate(&m).expect_err("empty weak static field must fail");
    assert!(error.message.contains("weak static"), "{}", error.message);
}

#[test]
fn core_weak_1_rejects_previous_on_weak_static_store() {
    let mut m = module(vec![block(
        0,
        vec![
            allocate(0),
            Instruction::StoreStatic {
                previous: Some(ValueId(1)),
                value: ValueId(0),
                ty: boxed(),
                span: span(),
                target: Box::new(crate::StaticRef {
                    class: "Box".into(),
                    field: "Watch".into(),
                }),
            },
            release(1),
            release(0),
        ],
        returns(),
    )]);
    m.weak_statics.insert(("Box".into(), "Watch".into()));
    let error = crate::validate(&m).expect_err("weak static store with previous must fail");
    assert!(error.message.contains("weak store"), "{}", error.message);
}

#[test]
fn core_weak_1_rejects_previous_on_weak_local_store() {
    let mut m = module(vec![block(
        0,
        vec![allocate(0), store(0, Some(1)), release(1), release(0)],
        returns(),
    )]);
    m.functions[1].weak_symbols.insert(SymbolId(0));
    let error = crate::validate(&m).expect_err("weak local store with previous must fail");
    assert!(error.message.contains("weak store"), "{}", error.message);
}

#[test]
fn core_weak_1_rejects_non_reference_weak_static_type() {
    let mut m = Module {
        functions: vec![function(
            FunctionKind::Entry,
            None,
            vec![block(
                0,
                vec![Instruction::LoadStatic {
                    destination: ValueId(0),
                    ty: Type::Integer(bn_types::IntegerType::Int32),
                    span: span(),
                    target: Box::new(crate::StaticRef {
                        class: "Box".into(),
                        field: "Watch".into(),
                    }),
                }],
                returns(),
            )],
        )],
        ..Module::default()
    };
    m.weak_statics.insert(("Box".into(), "Watch".into()));
    let error = crate::validate(&m).expect_err("primitive weak static must fail");
    assert!(
        error.message.contains("weak static field"),
        "{}",
        error.message
    );
}

#[test]
fn core_weak_1_rejects_indexed_weak_static_store() {
    let mut m = Module {
        functions: vec![function(
            FunctionKind::Entry,
            None,
            vec![block(
                0,
                vec![
                    Instruction::Constant {
                        destination: ValueId(0),
                        value: crate::Constant::Integer("0".into()),
                        ty: Type::Integer(bn_types::IntegerType::Int32),
                        span: span(),
                    },
                    Instruction::SetStaticIndex {
                        previous: None,
                        indices: vec![ValueId(0)],
                        value: ValueId(0),
                        ty: Type::Integer(bn_types::IntegerType::Int32),
                        span: span(),
                        target: Box::new(crate::StaticRef {
                            class: "Box".into(),
                            field: "Watch".into(),
                        }),
                    },
                ],
                returns(),
            )],
        )],
        ..Module::default()
    };
    m.weak_statics.insert(("Box".into(), "Watch".into()));
    let error = crate::validate(&m).expect_err("indexed weak static must fail");
    assert!(
        error
            .message
            .contains("weak static field cannot be indexed"),
        "{}",
        error.message
    );
}
