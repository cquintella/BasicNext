use std::io::Cursor;

use bn_frontend::lowering::lower_graph_validated;
use bn_frontend::module_graph::load;
use bn_frontend::semantic::analyze_modules;
use bn_interp::{HostEnv, execute_validated_with_host};
use bn_interpret_driver::environment::HostEnvDefaults;
use bn_ir::{
    BasicBlock, BlockId, Constant, Function, Instruction, Module, Terminator, validate_module,
};
use bn_llvm::{Target, lower_validated_module_for_target, validate_for};

fn span() -> bn_source::Span {
    let position = bn_source::Position {
        source_id: bn_source::Position::UNKNOWN_SOURCE,
        revision: bn_source::Position::UNKNOWN_REVISION,
        offset: 0,
        line: 1,
        column: 1,
    };
    bn_source::Span::new(position, position)
}

fn malformed_module() -> Module {
    Module {
        functions: vec![Function {
            name: "Start".into(),
            kind: bn_ir::FunctionKind::Entry,
            owner: None,
            asynchronous: false,
            parameters: Vec::new(),
            return_type: bn_types::Type::Named("VOID".into()),
            entry: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                instructions: Vec::new(),
                terminator: Terminator::Jump { target: BlockId(9) },
            }],
            weak_symbols: std::collections::HashSet::default(),
            symbol_names: std::collections::HashMap::default(),
            jumps: std::collections::HashMap::default(),
            span: span(),
        }],
        ..Module::default()
    }
}

#[test]
fn invalid_module_cannot_become_validated_ir() {
    let error = validate_module(malformed_module()).expect_err("invalid target");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn both_backends_accept_the_same_validated_artifact() {
    let graph = load(std::path::Path::new("examples/hello.bn")).expect("load example");
    let models = analyze_modules(&graph).expect("analyze example");
    let validated = lower_graph_validated(&graph, &models).expect("validate example");

    let llvm = lower_validated_module_for_target(&validated).expect("emit LLVM");
    assert!(llvm.contains("define"));

    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let code = execute_validated_with_host(
        &validated,
        &mut input,
        &mut output,
        &HostEnv::system(vec!["hello.bn".into()]).with_default_providers(),
    )
    .expect("interpret validated IR");
    assert_eq!(code, 0);
    assert!(!output.is_empty());
}

fn nested_default(dimensions: [u64; 2]) -> bn_ir::Module {
    function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Default {
            destination: bn_ir::ValueId(0),
            ty: bn_types::Type::Vector {
                element: Box::new(bn_types::Type::Integer(bn_types::IntegerType::Int32)),
                dimensions: dimensions.to_vec(),
            },
            dimensions: dimensions
                .map(|d| usize::try_from(d).expect("dimension fits"))
                .into(),
            dynamic_dimensions: Vec::new().into(),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }])
}

/// W4: valid IR the target cannot represent fails the support check, not
/// validation. A row longer than `u32::MAX` elements has no native layout;
/// a `[2][3]` default has one.
#[test]
fn target_support_is_checked_after_language_validation() {
    let validated = validate_module(nested_default([2, 5_000_000_000])).expect("valid IR");
    let error = validate_for(&validated, Target::Native).expect_err("row too long for LLVM");
    assert_eq!(error.code, "TARGET_UNSUPPORTED_TYPE");
    let validated = validate_module(nested_default([2, 3])).expect("valid IR");
    assert!(validate_for(&validated, Target::Native).is_ok());
}

#[test]
fn vector_default_with_string_element_is_supported_before_emit() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Default {
                destination: bn_ir::ValueId(0),
                ty: bn_types::Type::Vector {
                    element: Box::new(bn_types::Type::String),
                    dimensions: vec![2],
                },
                dimensions: vec![2].into(),
                dynamic_dimensions: Vec::new().into(),
                span: span(),
            },
            Instruction::Release {
                value: bn_ir::ValueId(0),
                destructor: None,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let validated = validate_module(module).expect("vector default is valid language IR");
    validate_for(&validated, Target::Native)
        .expect("LLVM supports fixed vectors whose element has a native representation");
}

#[test]
fn vector_default_with_oversized_dimension_is_rejected_before_emit() {
    let oversized = usize::try_from(u32::MAX).expect("test platform has 32-bit usize") + 1;
    let type_dimension = u64::try_from(oversized).expect("test dimension fits in u64");
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Default {
            destination: bn_ir::ValueId(0),
            ty: bn_types::Type::Vector {
                element: Box::new(bn_types::Type::Integer(bn_types::IntegerType::Int32)),
                dimensions: vec![type_dimension],
            },
            dimensions: vec![oversized].into(),
            dynamic_dimensions: Vec::new().into(),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let validated = validate_module(module).expect("oversized vector default is valid IR");
    let error = validate_for(&validated, Target::Native)
        .expect_err("LLVM index operands cannot represent this vector dimension");
    assert_eq!(error.code, "TARGET_UNSUPPORTED_TYPE");
}

#[test]
fn index_of_non_indexable_value_is_rejected_by_language_validation() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("0".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Index {
                destination: bn_ir::ValueId(2),
                object: bn_ir::ValueId(0),
                index: bn_ir::ValueId(1),
                ty: bn_types::Type::String,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("boolean is not indexable");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn index_result_must_match_the_indexed_element_type() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Vector {
                destination: bn_ir::ValueId(1),
                values: vec![bn_ir::ValueId(0)],
                ty: bn_types::Type::Vector {
                    element: Box::new(bn_types::Type::Integer(bn_types::IntegerType::Int32)),
                    dimensions: vec![1],
                },
                span: span(),
            },
            Instruction::Index {
                destination: bn_ir::ValueId(2),
                object: bn_ir::ValueId(1),
                index: bn_ir::ValueId(0),
                ty: bn_types::Type::String,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("index result must be integer");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
#[allow(clippy::too_many_lines)]
fn member_and_class_identity_names_cannot_be_empty() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::EnsureClass {
            class: String::new(),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty class identity");
    assert_eq!(error.code, "INVALID_IR");

    // Member with empty owner
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("0".to_string()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Member {
                destination: bn_ir::ValueId(1),
                object: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
                member: Box::new(bn_ir::MemberRef {
                    field: None,
                    name: "field".to_string(),
                    owner: String::new(),
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty member owner");
    assert_eq!(error.code, "INVALID_IR");

    // SetMember with empty owner
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("0".to_string()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::SetMember {
                previous: None,
                object: bn_ir::ValueId(0),
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
                member: Box::new(bn_ir::MemberRef {
                    field: None,
                    name: "field".to_string(),
                    owner: String::new(),
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty set_member owner");
    assert_eq!(error.code, "INVALID_IR");

    // StoreStatic with empty class
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("0".to_string()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::StoreStatic {
                previous: None,
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
                target: Box::new(bn_ir::StaticRef {
                    class: String::new(),
                    field: "f".to_string(),
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty store_static class");
    assert_eq!(error.code, "INVALID_IR");

    // Allocate with empty type_name
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Allocate {
            destination: bn_ir::ValueId(0),
            type_name: String::new(),
            arguments: Vec::new().into(),
            ty: bn_types::Type::Unknown,
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty allocate type_name");
    assert_eq!(error.code, "INVALID_IR");

    // Delete with empty destructor
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("0".to_string()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Release {
                value: bn_ir::ValueId(0),
                destructor: Some(String::new()),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty delete destructor");
    assert_eq!(error.code, "INVALID_IR");

    // SetField with empty path
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("0".to_string()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::SetField {
                previous: None,
                symbol: bn_ir::SymbolId(0),
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
                target: Box::new(bn_ir::FieldPath {
                    root_owner: String::new(),
                    path: vec![],
                    fields: None,
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("empty set_field path");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn dispatch_submit_requires_a_queue_and_function_task() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Boolean(false),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::DispatchSubmit {
                destination: bn_ir::ValueId(2),
                callee: Some(bn_ir::ValueId(0)),
                queue: Some(bn_ir::ValueId(0)),
                task: bn_ir::ValueId(1),
                arguments: Vec::new().into(),
                ty: bn_types::Type::Unknown,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("invalid dispatch operands");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn dispatch_await_requires_a_ticket_and_integer_timeout() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Boolean(false),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::DispatchAwait {
                destination: bn_ir::ValueId(2),
                ticket: bn_ir::ValueId(0),
                timeout: bn_ir::ValueId(1),
                ty: bn_types::Type::Unknown,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("invalid await operands");
    assert_eq!(error.code, "INVALID_IR");
}

/// `bnc` represents `EOF` constants;
/// target-support rejection (W4) stays covered by the vector and literal
/// cases.
#[test]
fn valid_eof_constant_passes_native_target_support() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Constant {
            destination: bn_ir::ValueId(0),
            value: Constant::EndOfFile,
            ty: bn_types::Type::EndOfFile,
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let validated = validate_module(module).expect("EOF is valid language IR");
    validate_for(&validated, Target::Native).expect("LLVM represents EOF constants");
}

#[test]
fn valid_numeric_constant_with_invalid_llvm_literal_is_rejected_before_emit() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Constant {
            destination: bn_ir::ValueId(0),
            value: Constant::Integer("not-an-integer".into()),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let validated = validate_module(module).expect("literal shape is valid language IR");
    let error = validate_for(&validated, Target::Native)
        .expect_err("LLVM must reject an unparsable numeric literal before emission");
    assert_eq!(error.code, "TARGET_UNSUPPORTED_OP");
}

#[test]
fn missing_start_is_a_target_entrypoint_rejection() {
    let module = Module::default();
    let validated = validate_module(module).expect("empty module is valid language IR");
    let error = validate_for(&validated, Target::Native).expect_err("LLVM needs Start");
    assert_eq!(error.code, "TARGET_UNSUPPORTED_ENTRYPOINT");
}

#[test]
fn validator_rejects_indexed_member_store_without_an_object_receiver() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("0".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::SetMemberIndex {
                previous: None,
                object: bn_ir::ValueId(0),
                indices: vec![bn_ir::ValueId(1)].into(),
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Boolean,
                span: span(),
                member: Box::new(bn_ir::MemberRef {
                    field: None,
                    name: "data".into(),
                    owner: "Fake".into(),
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("receiver must have object identity");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_an_indexed_store_without_indices() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Load {
                destination: bn_ir::ValueId(0),
                symbol: bn_ir::SymbolId::from_raw(0),
                ty: bn_types::Type::Named("Box".into()),
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::SetMemberIndex {
                previous: None,
                object: bn_ir::ValueId(0),
                indices: Vec::new().into(),
                value: bn_ir::ValueId(1),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
                member: Box::new(bn_ir::MemberRef {
                    field: None,
                    name: "data".into(),
                    owner: "Box".into(),
                }),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("indexed store needs an index");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_cyclic_class_layout_metadata() {
    let mut module = Module::default();
    module.class_model.bases.insert("A".into(), "B".into());
    module.class_model.bases.insert("B".into(), "A".into());
    let error = validate_module(module).expect_err("layout inheritance must be acyclic");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_dangling_class_layout_metadata() {
    let mut module = Module::default();
    module
        .class_model
        .bases
        .insert("Child".into(), "Parent".into());
    let error = validate_module(module).expect_err("layout classes must exist in the module");
    assert_eq!(error.code, "INVALID_IR");
}

fn function_with_blocks(blocks: Vec<BasicBlock>) -> Module {
    Module {
        functions: vec![Function {
            name: "Start".into(),
            kind: bn_ir::FunctionKind::Entry,
            owner: None,
            asynchronous: false,
            parameters: Vec::new(),
            return_type: bn_types::Type::Named("VOID".into()),
            entry: BlockId(0),
            blocks,
            weak_symbols: std::collections::HashSet::default(),
            symbol_names: std::collections::HashMap::default(),
            jumps: std::collections::HashMap::default(),
            span: span(),
        }],
        ..Module::default()
    }
}

#[test]
fn validator_rejects_value_defined_on_only_one_branch() {
    let module = function_with_blocks(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            }],
            terminator: Terminator::Branch {
                condition: bn_ir::ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: Vec::new(),
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(3),
            instructions: vec![Instruction::Print {
                values: vec![bn_ir::ValueId(1)],
                stream: bn_ir::OutputStream::Standard,
                span: span(),
            }],
            terminator: Terminator::Return { value: None },
        },
    ]);
    let error = validate_module(module).expect_err("join must require all-path definition");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_phi_without_every_reachable_predecessor() {
    let module = function_with_blocks(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            }],
            terminator: Terminator::Branch {
                condition: bn_ir::ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(2),
                value: Constant::Integer("2".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(3),
            instructions: vec![Instruction::Phi {
                destination: bn_ir::ValueId(3),
                incoming: vec![(BlockId(1), bn_ir::ValueId(1))],
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Return { value: None },
        },
    ]);
    let error = validate_module(module).expect_err("Phi must cover every predecessor");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_undefined_input_prompt() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Input {
            destination: bn_ir::ValueId(0),
            prompt: Some(bn_ir::ValueId(9)),
            ty: bn_types::Type::String,
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("prompt must be defined");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_undefined_dynamic_dimension() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Default {
            destination: bn_ir::ValueId(0),
            ty: bn_types::Type::String,
            dimensions: Vec::new().into(),
            dynamic_dimensions: vec![bn_ir::ValueId(9)].into(),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("dynamic dimension must be defined");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_a_copy_with_an_incompatible_value_type() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Copy {
                destination: bn_ir::ValueId(1),
                source: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("copy type must match the value");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_an_operator_with_incompatible_types() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Boolean(false),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Binary {
                destination: bn_ir::ValueId(2),
                operator: bn_ir::BinaryOp::Plus,
                left: bn_ir::ValueId(0),
                right: bn_ir::ValueId(1),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("boolean addition is invalid IR");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_an_invalid_cast() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Cast {
                destination: bn_ir::ValueId(1),
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("boolean-to-integer is invalid IR");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_a_call_through_a_non_function_value() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Call {
                destination: bn_ir::ValueId(1),
                callee: bn_ir::ValueId(0),
                arguments: Vec::new(),
                ty: bn_types::Type::Named("VOID".into()),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("boolean callee is invalid IR");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_console_control_with_a_non_console_value() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Beep {
                console: bn_ir::ValueId(0),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("console control needs HOST.Console");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_a_constant_with_an_incompatible_value_type() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Constant {
            destination: bn_ir::ValueId(0),
            value: Constant::Boolean(true),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("constant type mismatch must be rejected");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_incompatible_store_values() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Store {
                previous: None,
                symbol: bn_ir::SymbolId::from_raw(0),
                value: bn_ir::ValueId(0),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("store value must match its declared type");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_incompatible_member_and_field_values() {
    let boolean_constant = || Instruction::Constant {
        destination: bn_ir::ValueId(0),
        value: Constant::Boolean(true),
        ty: bn_types::Type::Boolean,
        span: span(),
    };
    let cases = [
        Instruction::SetMember {
            previous: None,
            object: bn_ir::ValueId(0),
            value: bn_ir::ValueId(0),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
            member: Box::new(bn_ir::MemberRef {
                field: None,
                name: "value".into(),
                owner: "Example".into(),
            }),
        },
        Instruction::SetField {
            previous: None,
            symbol: bn_ir::SymbolId::from_raw(0),
            value: bn_ir::ValueId(0),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
            target: Box::new(bn_ir::FieldPath {
                root_owner: "Example".into(),
                path: vec!["value".into()],
                fields: None,
            }),
        },
        Instruction::StoreStatic {
            previous: None,
            value: bn_ir::ValueId(0),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
            target: Box::new(bn_ir::StaticRef {
                class: "Example".into(),
                field: "value".into(),
            }),
        },
    ];
    for instruction in cases {
        let module = function_with_blocks(vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![boolean_constant(), instruction],
            terminator: Terminator::Return { value: None },
        }]);
        let error = validate_module(module).expect_err("assignment value must match its type");
        assert_eq!(error.code, "INVALID_IR");
    }
}

#[test]
fn validator_rejects_non_integer_indices_and_mismatched_vector_elements() {
    let index_module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::String("text".into()),
                ty: bn_types::Type::String,
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Boolean(false),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Index {
                destination: bn_ir::ValueId(2),
                object: bn_ir::ValueId(0),
                index: bn_ir::ValueId(1),
                ty: bn_types::Type::String,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(index_module).expect_err("index must be integer");
    assert_eq!(error.code, "INVALID_IR");

    let vector_module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Vector {
                destination: bn_ir::ValueId(1),
                values: vec![bn_ir::ValueId(0)],
                ty: bn_types::Type::Vector {
                    element: Box::new(bn_types::Type::Integer(bn_types::IntegerType::Int32)),
                    dimensions: vec![1],
                },
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(vector_module).expect_err("vector element type must match");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_a_vector_with_the_wrong_shape() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Vector {
                destination: bn_ir::ValueId(1),
                values: vec![bn_ir::ValueId(0)],
                ty: bn_types::Type::Vector {
                    element: Box::new(bn_types::Type::Integer(bn_types::IntegerType::Int32)),
                    dimensions: vec![2],
                },
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("vector shape mismatch must be rejected");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_non_boolean_branch_condition() {
    let module = function_with_blocks(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Branch {
                condition: bn_ir::ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        },
    ]);
    let error = validate_module(module).expect_err("integer branch condition must be rejected");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_return_value_for_void_function() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Constant {
            destination: bn_ir::ValueId(0),
            value: Constant::Integer("1".into()),
            ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
            span: span(),
        }],
        terminator: Terminator::Return {
            value: Some(bn_ir::ValueId(0)),
        },
    }]);
    let error = validate_module(module).expect_err("VOID function cannot return a value");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_duplicate_value_definitions() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Integer("2".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("SSA values must have one definition");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_rejects_phi_after_a_non_phi_instruction() {
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
            Instruction::Phi {
                destination: bn_ir::ValueId(1),
                incoming: Vec::new(),
                ty: bn_types::Type::Boolean,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let error = validate_module(module).expect_err("Phi must be at block start");
    assert_eq!(error.code, "INVALID_IR");
}

#[test]
fn validator_accepts_all_path_definitions_and_loop_reuse() {
    let module = function_with_blocks(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Boolean(true),
                ty: bn_types::Type::Boolean,
                span: span(),
            }],
            terminator: Terminator::Branch {
                condition: bn_ir::ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(1),
                value: Constant::Integer("1".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: vec![Instruction::Constant {
                destination: bn_ir::ValueId(2),
                value: Constant::Integer("2".into()),
                ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                span: span(),
            }],
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(3),
            instructions: vec![
                Instruction::Phi {
                    destination: bn_ir::ValueId(3),
                    incoming: vec![
                        (BlockId(1), bn_ir::ValueId(1)),
                        (BlockId(2), bn_ir::ValueId(2)),
                        (BlockId(3), bn_ir::ValueId(3)),
                    ],
                    ty: bn_types::Type::Integer(bn_types::IntegerType::Int32),
                    span: span(),
                },
                Instruction::Print {
                    values: vec![bn_ir::ValueId(3)],
                    stream: bn_ir::OutputStream::Standard,
                    span: span(),
                },
            ],
            terminator: Terminator::Branch {
                condition: bn_ir::ValueId(0),
                then_block: BlockId(3),
                else_block: BlockId(4),
            },
        },
        BasicBlock {
            id: BlockId(4),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        },
    ]);
    validate_module(module).expect("all incoming paths define the reused value");
}

/// The internal default of an alternative (0.7.md, "Alternative types:
/// identity and assignment", rule 5): the default of the first member, or
/// that member itself when it is `NULL`, `NA`, or `EOF`. Source programs
/// always write `=`, so the IR here is built by hand.
#[test]
fn alternative_default_is_the_first_members_default_on_both_backends() {
    use bn_types::{FloatType, IntegerType, Type};
    let cases = [
        (
            vec![Type::Integer(IntegerType::Int32), Type::Null],
            "0",
            "i32 4, 0",
        ),
        (
            vec![Type::Null, Type::Integer(IntegerType::Int32)],
            "NULL",
            "i32 13, 0",
        ),
        (
            vec![Type::NotAvailable, Type::Float(FloatType::Float64)],
            "NA",
            "i32 14, 0",
        ),
        // Not `EOF OR STRING`: that is the `INPUT` result form, still
        // without a general layout in `bnc`.
        (
            vec![Type::EndOfFile, Type::Integer(IntegerType::Int32)],
            "EOF",
            "i32 15, 0",
        ),
    ];
    for (members, printed, tag) in cases {
        let module = function_with_blocks(vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![
                Instruction::Default {
                    destination: bn_ir::ValueId(0),
                    ty: Type::Alternative(members.clone()),
                    dimensions: Vec::new().into(),
                    dynamic_dimensions: Vec::new().into(),
                    span: span(),
                },
                Instruction::Print {
                    values: vec![bn_ir::ValueId(0)],
                    stream: bn_ir::OutputStream::Standard,
                    span: span(),
                },
            ],
            terminator: Terminator::Return { value: None },
        }]);
        let validated = validate_module(module).expect("valid alternative default");
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::new();
        let code = execute_validated_with_host(
            &validated,
            &mut input,
            &mut output,
            &HostEnv::system(vec!["default.bn".into()]).with_default_providers(),
        )
        .unwrap_or_else(|error| panic!("bni default of {members:?}: {error:?}"));
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8_lossy(&output),
            format!("{printed}\n"),
            "{members:?}"
        );
        let llvm = lower_validated_module_for_target(&validated).expect("emit LLVM");
        assert!(
            llvm.contains(&format!(
                "%v0_tag = insertvalue {{ i32, ptr, i64 }} undef, {tag}"
            )),
            "bnc default of {members:?}:\n{llvm}"
        );
    }
}

/// `TARGET_UNSUPPORTED_HOST` is an internal invariant on the native target:
/// `bnc` lowers every HOST member the specification declares, so only a HOST
/// call the frontend already refuses reaches it. The guard is proved here,
/// in the phase that emits it, on valid language IR naming such a call.
#[test]
fn a_host_call_without_lowering_is_target_unsupported_host() {
    let mut point = span().start();
    point.line = 3;
    point.column = 5;
    let call_span = bn_source::Span::new(point, point);
    let void = bn_types::Type::Named("VOID".into());
    let module = function_with_blocks(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: bn_ir::ValueId(0),
                value: Constant::Function("HOST.Console.Unlowered".into()),
                ty: bn_types::Type::Function {
                    parameters: Vec::new(),
                    return_type: Box::new(void.clone()),
                },
                span: span(),
            },
            Instruction::Call {
                destination: bn_ir::ValueId(1),
                callee: bn_ir::ValueId(0),
                arguments: Vec::new(),
                ty: void,
                span: call_span,
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let validated = validate_module(module).expect("a call is valid language IR");
    let error = validate_for(&validated, Target::Native).expect_err("no LLVM lowering");
    assert_eq!(error.code, "TARGET_UNSUPPORTED_HOST");
    assert_eq!(
        (error.span.start().line, error.span.start().column),
        (3, 5),
        "the call's position, not Start's"
    );
    let spec = error.structured.as_ref().expect("structured diagnostic");
    assert_eq!(spec.id, bn_diag::DiagId::TARGET_UNSUPPORTED_HOST);
    assert_eq!(spec.id.fluent_id(), "target-unsupported-host");
    let rendered = bn_diag::Catalog::selected(None)
        .expect("load default catalog")
        .render(spec)
        .expect("catalog renders diagnostic spec");
    assert_eq!(rendered.code, "TARGET_UNSUPPORTED_HOST");
}
