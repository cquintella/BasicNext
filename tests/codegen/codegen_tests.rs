// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::fs;

use bn_ir::{BasicBlock, BlockId, Constant, Function, Instruction, Module, Terminator, ValueId};
use bn_llvm::lower_module;
use bn_source::{Position, Span};
use bn_types::{FloatType, IntegerType, Type};

fn span() -> Span {
    Span::new(
        Position {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
        Position {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
    )
}

fn start_module(blocks: Vec<BasicBlock>) -> Module {
    Module {
        source_name: Some("tests/codegen/manual.bn".into()),
        functions: vec![Function {
            name: "Start".into(),
            kind: bn_ir::FunctionKind::Entry,
            owner: None,
            asynchronous: false,
            parameters: Vec::new(),
            return_type: Type::Named("VOID".into()),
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

/// A gold module. `{version}` is the toolchain version. `{stdio_decls}` is
/// the host's stdout lock (Darwin `__stdoutp`, other POSIX `stdout`, the
/// Microsoft UCRT `__acrt_iob_func`). `{windows_binary_stdio}` is empty
/// except on Windows, where `main` sets binary mode before the policy call.
fn read_gold(path: &str) -> String {
    let gold = fs::read_to_string(path).expect("read gold fixture");
    let stdout = if cfg!(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "freebsd"
    )) {
        "__stdoutp"
    } else {
        "stdout"
    };
    let stdio_decls = if cfg!(windows) {
        "\
declare i32 @_setmode(i32, i32)
declare ptr @__acrt_iob_func(i32)
declare void @_lock_file(ptr)
declare void @_unlock_file(ptr)"
            .to_string()
    } else {
        format!(
            "\
@{stdout} = external global ptr
declare void @flockfile(ptr)
declare void @funlockfile(ptr)"
        )
    };
    let windows_binary_stdio = if cfg!(windows) {
        concat!(
            "  %winstdin = call i32 @_setmode(i32 0, i32 32768)\n",
            "  %winstdout = call i32 @_setmode(i32 1, i32 32768)\n",
            "  %winstderr = call i32 @_setmode(i32 2, i32 32768)\n",
        )
    } else {
        ""
    };
    gold.replace("{version}", env!("CARGO_PKG_VERSION"))
        .replace("{stdio_decls}", &stdio_decls)
        .replace("{windows_binary_stdio}", windows_binary_stdio)
}

#[test]
fn float32_special_constants_use_the_double_hex_encoding() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Float("NAN".into()),
                ty: Type::Float(FloatType::Float32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Float("INF".into()),
                ty: Type::Float(FloatType::Float32),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let llvm = lower_module(&module).expect("lower FLOAT32 special constants");
    // LLVM reads a hexadecimal `float` constant in the 64-bit encoding.
    assert!(
        llvm.contains("fadd float -0.0, 0x7FF8000000000000"),
        "{llvm}"
    );
    assert!(
        llvm.contains("fadd float -0.0, 0x7FF0000000000000"),
        "{llvm}"
    );
}

#[test]
fn lower_module_emits_contract_types_and_cfg() {
    let module = start_module(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![
                Instruction::Constant {
                    destination: ValueId(0),
                    value: Constant::Integer("1".into()),
                    ty: Type::Integer(IntegerType::Int32),
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(1),
                    value: Constant::Integer("2".into()),
                    ty: Type::Integer(IntegerType::Byte),
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(2),
                    value: Constant::Integer("3".into()),
                    ty: Type::Integer(IntegerType::UInt64),
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(3),
                    value: Constant::Float("1.5".into()),
                    ty: Type::Float(FloatType::Float32),
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(4),
                    value: Constant::Float("2.5".into()),
                    ty: Type::Float(FloatType::Float64),
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(5),
                    value: Constant::Boolean(true),
                    ty: Type::Boolean,
                    span: span(),
                },
            ],
            terminator: Terminator::Branch {
                condition: ValueId(5),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: Vec::new(),
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: Vec::new(),
            terminator: Terminator::Jump { target: BlockId(3) },
        },
        BasicBlock {
            id: BlockId(3),
            instructions: Vec::new(),
            terminator: Terminator::Return { value: None },
        },
    ]);
    let llvm = lower_module(&module).expect("lower typed CFG");
    assert_eq!(llvm, read_gold("tests/gold/llvm_typed_cfg.ll"));
}

#[test]
fn lower_module_emits_i32_overflow_trap() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer(i32::MAX.to_string()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("1".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Plus,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let llvm = lower_module(&module).expect("lower i32 overflow");
    assert_eq!(llvm, read_gold("tests/gold/llvm_i32_overflow.ll"));
}

#[test]
fn lower_module_folds_euclidean_div_and_remainder() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer("-5".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Div,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(3),
                value: Constant::Integer("-5".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(4),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(5),
                operator: bn_ir::BinaryOp::Percent,
                left: ValueId(3),
                right: ValueId(4),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let llvm = lower_module(&module).expect("fold euclidean DIV/%");
    assert!(llvm.contains("add i32 0, -2"), "{llvm}");
    assert!(llvm.contains("add i32 0, 1"), "{llvm}");
    assert!(!llvm.contains("sdiv"), "{llvm}");
}

#[test]
fn lower_module_emits_euclidean_div_for_non_constant_i32() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Default {
                destination: ValueId(0),
                ty: Type::Integer(IntegerType::Int32),
                dimensions: Vec::new().into(),
                dynamic_dimensions: Vec::new().into(),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Div,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let llvm = lower_module(&module).expect("lower runtime DIV");
    assert!(llvm.contains("sdiv i32"), "{llvm}");
    assert!(llvm.contains("icmp eq i32 %v1, 0"), "{llvm}");
    assert!(llvm.contains("trap_numeric_overflow"), "{llvm}");
}

#[test]
fn lower_module_emits_unsigned_div_and_traps_min_div_neg_one() {
    let unsigned = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Default {
                destination: ValueId(0),
                ty: Type::Integer(IntegerType::Byte),
                dimensions: Vec::new().into(),
                dynamic_dimensions: Vec::new().into(),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Byte),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Percent,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Byte),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let unsigned_llvm = lower_module(&unsigned).expect("lower BYTE remainder");
    assert!(unsigned_llvm.contains("urem i8"), "{unsigned_llvm}");
    assert!(!unsigned_llvm.contains("srem"), "{unsigned_llvm}");

    let overflow = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer(i32::MIN.to_string()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("-1".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Div,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let overflow_llvm = lower_module(&overflow).expect("lower INT32_MIN DIV -1");
    assert!(
        overflow_llvm.contains("trap_numeric_overflow"),
        "{overflow_llvm}"
    );
    assert!(
        overflow_llvm.contains("icmp eq i32 %v0, -2147483648"),
        "{overflow_llvm}"
    );
}

#[test]
fn lower_module_folds_int32_min_euclidean_remainder() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer(i32::MIN.to_string()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("-1".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Percent,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let llvm = lower_module(&module).expect("fold INT32_MIN % -1");
    assert!(llvm.contains("add i32 0, 0"), "{llvm}");
    assert!(!llvm.contains("srem"), "{llvm}");
}

#[test]
fn lower_module_folds_power_shift_and_integer_not() {
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer("2".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(2),
                operator: bn_ir::BinaryOp::Power,
                left: ValueId(0),
                right: ValueId(1),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(3),
                value: Constant::Integer("1".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(4),
                value: Constant::Integer("3".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Binary {
                destination: ValueId(5),
                operator: bn_ir::BinaryOp::Shl,
                left: ValueId(3),
                right: ValueId(4),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(6),
                value: Constant::Integer("0".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Unary {
                destination: ValueId(7),
                operator: bn_ir::UnaryOp::Not,
                operand: ValueId(6),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(2) },
    }]);
    let llvm = lower_module(&module).expect("fold power/shift/not");
    assert!(llvm.contains("add i32 0, 8"), "{llvm}");
    assert!(llvm.contains("add i32 0, -1"), "{llvm}");
}

#[test]
fn lower_module_casts_integer_to_boolean_and_traps_narrowing_overflow() {
    let boolean = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Integer("1".into()),
                ty: Type::Integer(IntegerType::Int32),
                span: span(),
            },
            Instruction::Cast {
                destination: ValueId(1),
                value: ValueId(0),
                ty: Type::Boolean,
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let llvm = lower_module(&boolean).expect("cast to BOOLEAN");
    assert!(
        llvm.contains("or i1 0, 1") || llvm.contains("icmp ne i32"),
        "{llvm}"
    );

    let overflow = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Default {
                destination: ValueId(0),
                ty: Type::Integer(IntegerType::Int32),
                dimensions: Vec::new().into(),
                dynamic_dimensions: Vec::new().into(),
                span: span(),
            },
            Instruction::Cast {
                destination: ValueId(1),
                value: ValueId(0),
                ty: Type::Integer(IntegerType::Byte),
                span: span(),
            },
        ],
        terminator: Terminator::Stop { code: ValueId(1) },
    }]);
    let overflow_llvm = lower_module(&overflow).expect("narrowing overflow check");
    assert!(
        overflow_llvm.contains("trap_numeric_overflow"),
        "{overflow_llvm}"
    );
}

#[test]
fn lower_module_emits_dead_vector_path() {
    let module = start_module(vec![
        BasicBlock {
            id: BlockId(0),
            instructions: vec![
                Instruction::Constant {
                    destination: ValueId(0),
                    value: Constant::Boolean(true),
                    ty: Type::Boolean,
                    span: span(),
                },
                Instruction::Constant {
                    destination: ValueId(1),
                    value: Constant::Integer("7".into()),
                    ty: Type::Integer(IntegerType::Int32),
                    span: span(),
                },
            ],
            terminator: Terminator::Branch {
                condition: ValueId(0),
                then_block: BlockId(1),
                else_block: BlockId(2),
            },
        },
        BasicBlock {
            id: BlockId(1),
            instructions: vec![Instruction::Print {
                values: vec![ValueId(1)],
                stream: bn_ir::OutputStream::Standard,
                span: span(),
            }],
            terminator: Terminator::Return { value: None },
        },
        BasicBlock {
            id: BlockId(2),
            instructions: vec![Instruction::Vector {
                destination: ValueId(2),
                values: vec![ValueId(1)],
                ty: Type::Vector {
                    element: Box::new(Type::Integer(IntegerType::Int32)),
                    dimensions: vec![1],
                },
                span: span(),
            }],
            terminator: Terminator::Return { value: None },
        },
    ]);
    let llvm = lower_module(&module).expect("vector lowering");
    assert!(llvm.contains("alloca [1 x i32]"));
    assert!(llvm.contains("insertvalue { ptr, i32 }"));
}

#[test]
fn lower_module_emits_bn_rt_clock_and_console_calls() {
    let clock = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::Function("HOST.Clock.Now".into()),
                ty: Type::Function {
                    parameters: Vec::new(),
                    return_type: Box::new(Type::Integer(IntegerType::Int64)),
                },
                span: span(),
            },
            Instruction::Call {
                destination: ValueId(1),
                callee: ValueId(0),
                arguments: Vec::new(),
                ty: Type::Integer(IntegerType::Int64),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let llvm = lower_module(&clock).expect("lower HOST.Clock.Now");
    assert!(llvm.contains("declare i64 @bn_rt_clock_now()"), "{llvm}");
    assert!(llvm.contains("call i64 @bn_rt_clock_now()"), "{llvm}");

    let mut permitted_clock = clock;
    permitted_clock.host_uses.clock = Some(span());
    let llvm = lower_module(&permitted_clock).expect("lower permitted HOST.Clock.Now");
    assert!(
        llvm.contains("call i32 @bn_rt_policy_init(i32 1, i64 1)"),
        "{llvm}"
    );

    let cls = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![
            Instruction::Constant {
                destination: ValueId(0),
                value: Constant::HostConsole,
                ty: Type::HostConsole,
                span: span(),
            },
            Instruction::Constant {
                destination: ValueId(1),
                value: Constant::Function("HOST.Console.Cls".into()),
                ty: Type::Function {
                    parameters: Vec::new(),
                    return_type: Box::new(Type::Named("VOID".into())),
                },
                span: span(),
            },
            Instruction::Call {
                destination: ValueId(2),
                callee: ValueId(1),
                arguments: Vec::new(),
                ty: Type::Named("VOID".into()),
                span: span(),
            },
        ],
        terminator: Terminator::Return { value: None },
    }]);
    let mut cls = cls;
    cls.console_import = Some(span());
    let llvm = lower_module(&cls).expect("lower HOST.Console.Cls");
    assert!(
        llvm.contains("call i32 @bn_rt_policy_init(i32 1, i64 2)"),
        "{llvm}"
    );
    assert!(llvm.contains("declare i32 @bn_rt_console_cls()"), "{llvm}");
    assert!(llvm.contains("call i32 @bn_rt_console_cls()"), "{llvm}");
    assert!(llvm.contains("trap_bn_rt"), "{llvm}");
}

#[test]
fn scalar_default_lowers_optional_scalar_tuples_without_panicking() {
    let opt_int_ty = Type::Alternative(vec![Type::Integer(IntegerType::Int32), Type::Null]);
    let module = start_module(vec![BasicBlock {
        id: BlockId(0),
        instructions: vec![Instruction::Default {
            destination: ValueId(0),
            ty: opt_int_ty,
            dimensions: Vec::new().into(),
            dynamic_dimensions: Vec::new().into(),
            span: span(),
        }],
        terminator: Terminator::Return { value: None },
    }]);
    let llvm = lower_module(&module).expect("lower optional integer default");
    // The general alternative layout `{ tag, ptr, i64 }`: the default of the
    // first member, INT32 zero (tag 4, `bn_types::alternatives::member_code`).
    assert!(
        llvm.contains("%v0_tag = insertvalue { i32, ptr, i64 } undef, i32 4, 0"),
        "{llvm}"
    );
    assert!(
        llvm.contains("%v0 = insertvalue { i32, ptr, i64 } %v0_ptr, i64 0, 2"),
        "{llvm}"
    );
}

/// The native code lowered for a program whose `Start` releases a fixed
/// vector of `length` STRINGs.
fn llvm_for_string_vector(length: usize) -> String {
    let directory =
        super::support::TestDir::new("codegen-vector-arc").expect("create test directory");
    let path = directory.join("main.bn");
    let source = format!(
        "FUNCTION Start() AS VOID\n    LET words AS STRING[{length}]\n    words[0] = \"a\"\n    PRINT words[0]\nEND FUNCTION\n"
    );
    fs::write(&path, source).expect("write main.bn");
    let graph = bn_frontend::module_graph::load(&path).expect("load program");
    let models = bn_frontend::semantic::analyze_modules(&graph).expect("analyze program");
    let module =
        bn_frontend::lowering::lower_graph_validated(&graph, &models).expect("lower program");
    lower_module(module.as_module()).expect("lower to LLVM")
}

/// Retaining and releasing a fixed vector walks its elements in one loop:
/// the native code does not grow with the vector's length.
#[test]
fn fixed_vector_ownership_is_one_loop_whatever_the_length() {
    let short = llvm_for_string_vector(3);
    let long = llvm_for_string_vector(3000);
    assert_eq!(
        short.lines().count(),
        long.lines().count(),
        "the lowered program grew with the vector's length"
    );
    assert!(long.contains("getelementptr inbounds"), "{long}");
}
