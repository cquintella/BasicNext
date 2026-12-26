use super::first_unused_value;
use bn_ir::{
    BasicBlock, BlockId, Constant, Function, FunctionKind, Instruction, Terminator, Type, ValueId,
};

fn constant(destination: u32) -> Instruction {
    Instruction::Constant {
        destination: ValueId(destination),
        value: Constant::Integer("1".into()),
        ty: Type::Integer(bn_types::IntegerType::Int32),
        span: crate::traps::unknown_span(),
    }
}

/// A value the analysis did not type still bounds the synthetic ids: the
/// first one is above every destination of the function.
#[test]
fn a_synthetic_value_is_above_every_defined_value() {
    let function = Function {
        name: "f".into(),
        kind: FunctionKind::User,
        owner: None,
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: std::collections::HashSet::new(),
        return_type: Type::Null,
        entry: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            instructions: vec![constant(3), constant(41)],
            terminator: Terminator::Return { value: None },
        }],
        symbol_names: std::collections::HashMap::new(),
        jumps: std::collections::HashMap::new(),
        span: crate::traps::unknown_span(),
    };
    assert_eq!(first_unused_value(&function, [ValueId(3)].into_iter()), 42);
    assert_eq!(
        first_unused_value(&function, [ValueId(99)].into_iter()),
        100
    );
}

#[test]
fn policy_bits_are_the_runtime_bits() {
    use bn_capability::CapabilitySet;
    use bn_ir::{Module, ModuleId};

    let span = Some(crate::traps::unknown_span());
    let cases = [
        (
            Module {
                host_uses: bn_ir::HostUses {
                    clock: span,
                    ..bn_ir::HostUses::default()
                },
                ..Module::default()
            },
            bn_capability::POLICY_CLOCK,
            0x01,
        ),
        (
            Module {
                console_import: span,
                ..Module::default()
            },
            bn_capability::POLICY_CONSOLE,
            0x02,
        ),
        (
            Module {
                filesystem_import: span,
                ..Module::default()
            },
            bn_capability::POLICY_FILESYSTEM,
            0x04,
        ),
        (
            Module {
                host_uses: bn_ir::HostUses {
                    net: span,
                    ..bn_ir::HostUses::default()
                },
                ..Module::default()
            },
            bn_capability::POLICY_NET,
            0x08,
        ),
        (
            Module {
                library_modules: [(ModuleId(1), "probe".into())].into(),
                ..Module::default()
            },
            bn_capability::POLICY_DISPATCH,
            0x10,
        ),
        (
            Module {
                host_uses: bn_ir::HostUses {
                    random: span,
                    ..bn_ir::HostUses::default()
                },
                ..Module::default()
            },
            bn_capability::POLICY_RANDOM,
            0x20,
        ),
        (
            Module {
                host_uses: bn_ir::HostUses {
                    exec: span,
                    ..bn_ir::HostUses::default()
                },
                ..Module::default()
            },
            bn_capability::POLICY_EXEC,
            0x40,
        ),
        (
            Module {
                host_uses: bn_ir::HostUses {
                    env: span,
                    ..bn_ir::HostUses::default()
                },
                ..Module::default()
            },
            bn_capability::POLICY_ENV,
            0x80,
        ),
    ];
    assert_eq!(
        bn_ir::capability_ceiling(&Module::default()),
        CapabilitySet::EMPTY
    );
    for (module, runtime_bit, version_one_bit) in cases {
        assert_eq!(runtime_bit, version_one_bit, "version 1 mask changed");
        assert_eq!(
            Some(bn_ir::capability_ceiling(&module)),
            CapabilitySet::from_bits(runtime_bit)
        );
    }

    let binding = bn_ir::binding::BindingTable {
        uses: vec!["Console".into(), "FileSystem".into()],
        ..bn_ir::binding::BindingTable::default()
    };
    let with_library = Module {
        library_modules: [(ModuleId(1), "BNLog".into())].into(),
        library_bindings: [(ModuleId(1), std::sync::Arc::new(binding))].into(),
        ..Module::default()
    };
    assert_eq!(
        Some(bn_ir::capability_ceiling(&with_library)),
        CapabilitySet::from_bits(
            bn_capability::POLICY_CONSOLE
                | bn_capability::POLICY_FILESYSTEM
                | bn_capability::POLICY_DISPATCH
        )
    );
}
