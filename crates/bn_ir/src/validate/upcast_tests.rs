use super::*;
use crate::Module;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

fn make_test_module() -> Module {
    Module {
        source_name: None,
        functions: Vec::new(),
        field_names: Vec::new(),
        field_layouts: BTreeMap::new(),
        weak_statics: BTreeSet::new(),
        class_model: bn_types::class_model::ClassModel::default(),
        interfaces: BTreeSet::new(),
        library_modules: HashMap::new(),
        library_bindings: HashMap::new(),
        filesystem_import: None,
        host_uses: crate::HostUses::default(),
        console_import: None,
        native_without_library: None,
    }
}

/// Declares `classes` as valid IR (a `$fields` prologue and an empty
/// layout each), so a test fails only on the rule it exercises.
fn parameter(class: &str) -> crate::Parameter {
    crate::Parameter {
        symbol: crate::SymbolId(0),
        ty: Type::Named(class.into()),
    }
}

fn declare_classes(
    module: &mut Module,
    classes: &[&str],
    span: bn_source::Span,
) -> Vec<crate::Function> {
    use crate::{BasicBlock, BlockId, FieldLayout, Function, FunctionKind, Terminator};

    let mut functions = Vec::new();
    for class in classes {
        module.field_layouts.insert(
            (*class).to_string(),
            FieldLayout {
                owner: (*class).into(),
                fields: Vec::new(),
                span,
            },
        );
        functions.push(Function {
            name: format!("{class}.$fields"),
            kind: FunctionKind::FieldInit,
            owner: Some((*class).into()),
            asynchronous: false,
            parameters: vec![parameter(class)],
            weak_symbols: HashSet::new(),
            return_type: Type::Named("VOID".into()),
            entry: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                instructions: Vec::new(),
                terminator: Terminator::Return { value: None },
            }],
            symbol_names: std::collections::HashMap::new(),
            jumps: std::collections::HashMap::new(),
            span,
        });
    }
    functions
}

#[test]
fn upcast_compatible_reaches_classes_but_widens_no_number() {
    let mut module = make_test_module();
    module.class_model.add_base("Dog", "Animal");
    let vector = |element: Type| Type::Vector {
        element: Box::new(element),
        dimensions: vec![bn_types::Dimension::Fixed(2)],
    };
    let dog = Type::Named("Dog".into());
    let animal = Type::Named("Animal".into());

    assert!(upcast_compatible(&module, &dog, &animal));
    assert!(upcast_compatible(
        &module,
        &vector(dog.clone()),
        &vector(animal.clone())
    ));
    assert!(!upcast_compatible(&module, &animal, &dog));
    // The class model never widens a number: an INT32 element or a vector
    // of them is not a FLOAT64 one (W2).
    let int32 = Type::Integer(bn_types::IntegerType::Int32);
    let float64 = Type::Float(bn_types::FloatType::Float64);
    assert!(!upcast_compatible(&module, &int32, &float64));
    assert!(!upcast_compatible(
        &module,
        &vector(Type::IntegerLiteral("1".into())),
        &vector(float64)
    ));
}

#[test]
fn upcast_argument_accepted_by_call_types_compatible() {
    let mut module = make_test_module();
    module.class_model.add_base("Dog", "Animal");
    module.class_model.add_base("Puppy", "Dog");

    let dog_ty = Type::Named("Dog".into());
    let animal_ty = Type::Named("Animal".into());
    let puppy_ty = Type::Named("Puppy".into());
    let unrelated_ty = Type::Named("Car".into());

    assert!(call_types_compatible_with_module(
        &module, &dog_ty, &animal_ty
    ));
    assert!(call_types_compatible_with_module(
        &module, &puppy_ty, &animal_ty
    ));
    assert!(call_types_compatible_with_module(
        &module, &puppy_ty, &dog_ty
    ));
    assert!(!call_types_compatible_with_module(
        &module, &animal_ty, &dog_ty
    ));
    assert!(!call_types_compatible_with_module(
        &module,
        &unrelated_ty,
        &animal_ty
    ));
}

#[test]
#[allow(clippy::similar_names)]
fn validation_rejects_argument_whose_class_is_not_an_upcast() {
    use crate::{
        BasicBlock, BlockId, Constant, Function, FunctionKind, Instruction, Terminator, ValueId,
    };
    use bn_source::{Position, Revision, SourceId, Span};

    let span = Span::new(
        Position {
            source_id: SourceId(1),
            revision: Revision(1),
            offset: 0,
            line: 1,
            column: 1,
        },
        Position {
            source_id: SourceId(1),
            revision: Revision(1),
            offset: 0,
            line: 1,
            column: 1,
        },
    );

    let mut module = make_test_module();
    module.class_model.add_base("Dog", "Animal");
    let mut functions = declare_classes(&mut module, &["Animal", "Dog", "Car"], span);

    // Callee: TakeAnimal(a AS Animal) -> VOID
    let callee = Function {
        name: "TakeAnimal".into(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: vec![parameter("Animal")],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span,
    };

    // Caller calls TakeAnimal with an unrelated class "Car"
    let caller = Function {
        name: "Start".into(),
        kind: FunctionKind::Entry,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![
                Instruction::Allocate {
                    destination: ValueId(0),
                    type_name: "Car".into(),
                    arguments: Vec::new().into(),
                    ty: Type::Named("Car".into()),
                    span,
                },
                Instruction::Constant {
                    destination: ValueId(1),
                    value: Constant::Function("TakeAnimal".into()),
                    ty: Type::Function {
                        parameters: vec![Type::Named("Animal".into())],
                        return_type: Box::new(Type::Named("VOID".into())),
                    },
                    span,
                },
                Instruction::Call {
                    destination: ValueId(2),
                    callee: ValueId(1),
                    arguments: vec![ValueId(0)],
                    ty: Type::Named("VOID".into()),
                    span,
                },
                Instruction::Release {
                    value: ValueId(0),
                    destructor: None,
                    span,
                },
            ],
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span,
    };

    functions.extend([callee, caller]);
    module.functions = functions;
    let result = crate::validate(&module);
    assert!(
        result.is_err(),
        "validation should reject non-upcast argument"
    );
    let diag = result.unwrap_err();
    assert_eq!(diag.code, "INVALID_IR");
    assert!(diag.message.contains("call arguments"), "{}", diag.message);
}

/// A function returning `Animal` accepts a `Dog` value (upcast) and
/// rejects an unrelated `Car`, through the same rule as arguments.
#[test]
fn return_accepts_an_upcast_and_rejects_an_unrelated_class() {
    use crate::{BasicBlock, BlockId, Function, FunctionKind, Instruction, Terminator, ValueId};
    use bn_source::{Position, Revision, SourceId, Span};

    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    let span = Span::new(position, position);
    let returning = |class: &str| Function {
        name: "Make".into(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Named("Animal".into()),
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![Instruction::Allocate {
                destination: ValueId(0),
                type_name: class.into(),
                arguments: Vec::new().into(),
                ty: Type::Named(class.into()),
                span,
            }],
            terminator: Terminator::Return {
                value: Some(ValueId(0)),
            },
        }],
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span,
    };

    let mut module = make_test_module();
    module.class_model.add_base("Dog", "Animal");
    let classes = declare_classes(&mut module, &["Animal", "Dog", "Car"], span);
    let with = |made: &str| {
        let mut functions = classes.clone();
        functions.push(returning(made));
        functions
    };
    module.functions = with("Dog");
    assert!(
        crate::validate(&module).is_ok(),
        "{:?}",
        crate::validate(&module)
    );

    module.functions = with("Car");
    let diagnostic = crate::validate(&module).expect_err("unrelated class returned");
    assert_eq!(diagnostic.code, "INVALID_IR");
}

/// A length known only when the program runs is no proof of the one a type
/// states, at any boundary of the IR.
#[test]
fn a_computed_dimension_is_refused_where_a_written_one_is_declared() {
    use bn_types::Dimension::{Computed, Fixed, Open};
    let module = make_test_module();
    let vector = |dimensions: &[bn_types::Dimension]| Type::Vector {
        element: Box::new(Type::String),
        dimensions: dimensions.to_vec(),
    };
    for unknown in [Computed, Open] {
        for (actual, expected) in [
            (vector(&[unknown]), vector(&[Fixed(2)])),
            (vector(&[Fixed(2), unknown]), vector(&[Fixed(2), Fixed(3)])),
        ] {
            assert!(!upcast_compatible(&module, &actual, &expected));
            assert!(!assignment_types_compatible(&actual, &expected));
            assert!(!call_types_compatible(&actual, &expected));
            assert!(upcast_compatible(&module, &expected, &actual));
            assert!(assignment_types_compatible(&expected, &actual));
            assert!(call_types_compatible(&expected, &actual));
        }
    }
}
