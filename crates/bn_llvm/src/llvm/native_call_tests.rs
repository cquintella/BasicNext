// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Lowering of native library calls: the emitted IR of each convention and
//! the forms the backend refuses.

use super::*;
use bn_ir::binding::{AbiType, BindingTable, NativeBinding, Receiver, ResultConvention};
use std::collections::{BTreeMap, HashMap, HashSet};

/// `lower_native_call` at block 0 of a fresh function.
fn lower_in_test(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    binding: &NativeBinding,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
) {
    let mut state = crate::EmissionState::for_tests();
    let mut site = CallSite {
        block_id: BlockId(0),
        state: &mut state,
    };
    lower_native_call(text, &mut site, destination, binding, arguments, analysis);
}

fn static_binding(parameters: Vec<AbiType>) -> NativeBinding {
    NativeBinding {
        symbol: "bn_test_widget_create".into(),
        parameters,
        result: ResultConvention::Value(AbiType::Handle),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    }
}

#[test]
fn native_constructor_call_passes_the_new_object_first() {
    let binding = static_binding(vec![AbiType::String]);
    assert!(is_constructor_call("#3.Widget.CONSTRUCTOR"));
    assert!(call_arity_matches("#3.Widget.CONSTRUCTOR", &binding, 2));
    assert!(!call_arity_matches("#3.Widget.CONSTRUCTOR", &binding, 1));
}

#[test]
fn str_construct_1_stop_constructor_rejects_zero_handle_after_success() {
    let module = Module::default();
    let analysis = test_analysis(&module, HashMap::new());
    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_create_handle".into(),
        parameters: vec![],
        result: ResultConvention::ValueOrStop(AbiType::Handle),
        receiver: Receiver::Static,
        stops: vec![bn_diag::DiagId::ALLOCATION_TOO_LARGE],
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };
    lower_in_test(&mut text, ValueId(71), &binding, &[], &analysis);
    let rendered = text.render();
    assert!(
        rendered.contains("icmp eq i64 %nbh71, 0"),
        "zero handle must be checked"
    );
    assert!(
        rendered.contains("bn_rt_library_stop"),
        "invalid success stops"
    );
}

#[test]
fn an_address_is_the_same_value_whether_its_member_stops_or_not() {
    for result in [
        ResultConvention::Value(AbiType::Address),
        ResultConvention::ValueOrStop(AbiType::Address),
    ] {
        let module = Module::default();
        let analysis = test_analysis(&module, HashMap::new());
        let mut text = crate::ir::LlvmModule::new();
        let binding = NativeBinding {
            result,
            ..static_binding(vec![])
        };
        lower_in_test(&mut text, ValueId(7), &binding, &[], &analysis);
        let rendered = text.render();
        assert!(
            rendered.contains("ptr %nbaddr7, 1"),
            "{result:?}: {rendered}"
        );
        let value = rendered
            .lines()
            .find(|line| line.trim_start().starts_with("%v7 ="))
            .expect("the value of the call");
        assert!(
            value.contains("insertvalue { i1, ptr, i64 }"),
            "{result:?}: {value}"
        );
    }
}

#[test]
fn native_lowering_refuses_the_forms_it_has_no_marshaling_for() {
    let with = |parameters: Vec<AbiType>, result| NativeBinding {
        symbol: "bn_test_member".into(),
        parameters,
        result,
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };
    for value in [AbiType::Endpoint, AbiType::Cidr] {
        let binding = with(vec![], ResultConvention::Value(value));
        assert!(!lowering_supported(&binding), "{value:?} value");
    }
    for value in [
        AbiType::Bytes,
        AbiType::Callback,
        AbiType::Endpoint,
        AbiType::Cidr,
        AbiType::Struct,
    ] {
        let binding = with(vec![], ResultConvention::ValueOrError(value));
        assert!(!lowering_supported(&binding), "{value:?} OR Error");
    }
    for value in [
        AbiType::Int32,
        AbiType::Int64,
        AbiType::Float64,
        AbiType::Boolean,
        AbiType::Handle,
        AbiType::String,
        AbiType::Address,
    ] {
        let binding = with(vec![value], ResultConvention::ValueOrError(value));
        assert!(lowering_supported(&binding), "{value:?} OR Error supported");
    }
}

#[test]
fn native_static_member_call_passes_only_its_parameters() {
    let binding = static_binding(vec![AbiType::String]);
    assert!(!is_constructor_call("#3.Widget.Open"));
    assert!(call_arity_matches("#3.Widget.Open", &binding, 1));
    assert!(!call_arity_matches("#3.Widget.Open", &binding, 2));
}

fn test_analysis(module: &Module, values: HashMap<ValueId, Type>) -> LoweringAnalysis<'_> {
    LoweringAnalysis {
        function_values: HashSet::new(),
        module,
        values,
        symbols: HashMap::new(),
        functions: HashMap::new(),
        strings: Vec::new(),
        constant_literals: crate::vector_literals::ConstantLiterals::default(),
        input_count: 0,
        released_symbols: HashSet::new(),
        caller_struct_results: HashSet::new(),
        previous_struct_storage: HashSet::new(),
        previous_owned_field_payloads: HashSet::new(),
        dynamic_vector_buffers: HashSet::new(),
        consumable_string_concats: HashSet::new(),
        uses_string_concat: false,
        uses_bn_rt: true,
        uses_arc: false,
        uses_temporal: false,
        uses_float_print: false,
        uses_string_ops: false,
        uses_temporal_print: false,
        uses_heap: false,
        multi_defs: HashSet::new(),
        intrinsics: std::collections::BTreeSet::new(),
    }
}

#[test]
fn native_binding_resolves_from_module_descriptors() {
    let mut module = Module::default();
    let module_id = bn_ir::ModuleId(1);
    module.library_modules.insert(module_id, "BNKit".into());

    let mut members = BTreeMap::new();
    members.insert(
        "Widget.DoWork".into(),
        MemberBinding::Native(NativeBinding {
            symbol: "bn_test_widget_do_work".into(),
            parameters: vec![AbiType::Int32],
            result: ResultConvention::Void,
            receiver: Receiver::Instance,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let table = BindingTable {
        version: 2,
        abi: None,
        archive: "libbntest.a".into(),
        members,
        ..BindingTable::default()
    };
    module
        .library_bindings
        .insert(module_id, std::sync::Arc::new(table));

    let binding = native_binding(&module, "#1.Widget.DoWork");
    assert!(binding.is_some());
    let b = binding.unwrap();
    assert_eq!(b.symbol, "bn_test_widget_do_work");
    assert_eq!(b.receiver, Receiver::Instance);
    assert_eq!(b.parameters, vec![AbiType::Int32]);
    assert_eq!(b.result, ResultConvention::Void);

    assert!(native_binding(&module, "#1.Widget.Missing").is_none());
    assert!(native_binding(&module, "#99.Widget.DoWork").is_none());
    assert!(native_binding(&module, "PlainFunction").is_none());
    // Without its module, the name is the program's own function.
    assert!(native_binding(&module, "Widget.DoWork").is_none());
}

#[test]
fn lower_native_call_void_infallible() {
    let module = Module::default();
    let mut values = HashMap::new();
    values.insert(ValueId(1), Type::Integer(IntegerType::Int32));
    values.insert(ValueId(2), Type::Named("STRING".into()));
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_void_call".into(),
        parameters: vec![AbiType::Int32, AbiType::String],
        result: ResultConvention::Void,
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(
        &mut text,
        ValueId(3),
        &binding,
        &[ValueId(1), ValueId(2)],
        &analysis,
    );

    let rendered = text.render();
    assert!(rendered.contains("declare void @test_void_call(i32, ptr)"));
    assert!(rendered.contains("call void @test_void_call(i32 %v1, ptr %v2)"));
}

#[test]
fn lower_native_call_instance_receiver() {
    let module = Module::default();
    let mut values = HashMap::new();
    values.insert(ValueId(10), Type::Named("Widget".into()));
    values.insert(ValueId(11), Type::Integer(IntegerType::Int64));
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_instance_call".into(),
        parameters: vec![AbiType::Int64],
        result: ResultConvention::VoidOrError,
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(
        &mut text,
        ValueId(12),
        &binding,
        &[ValueId(10), ValueId(11)],
        &analysis,
    );

    let rendered = text.render();
    assert!(rendered.contains("declare i32 @test_instance_call(i64, i64)"));
    assert!(rendered.contains("%nbh12_recv = ptrtoint ptr %v10 to i64"));
    assert!(rendered.contains("call i32 @test_instance_call(i64 %nbh12_recv, i64 %v11)"));
    assert!(rendered.contains("call ptr @bn_rt_error_take"));
}

#[test]
fn lower_native_call_value_or_error_handle() {
    let module = Module::default();
    let mut values = HashMap::new();
    values.insert(ValueId(20), Type::Named("STRING".into()));
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_create_handle".into(),
        parameters: vec![AbiType::String],
        result: ResultConvention::ValueOrError(AbiType::Handle),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(&mut text, ValueId(21), &binding, &[ValueId(20)], &analysis);

    let rendered = text.render();
    assert!(rendered.contains("declare i32 @test_create_handle(ptr, ptr)"));
    assert!(rendered.contains("%nbout21 = alloca i64"));
    assert!(rendered.contains("store i64 0, ptr %nbout21"));
    assert!(rendered.contains("call i32 @test_create_handle(ptr %v20, ptr %nbout21)"));
    assert!(rendered.contains("%nbval21 = load i64, ptr %nbout21"));
}

#[test]
fn lower_native_call_value_or_error_string() {
    let module = Module::default();
    let mut values = HashMap::new();
    values.insert(ValueId(30), Type::Integer(IntegerType::Int64));
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_read_string".into(),
        parameters: vec![AbiType::Int64],
        result: ResultConvention::ValueOrError(AbiType::String),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(&mut text, ValueId(31), &binding, &[ValueId(30)], &analysis);

    let rendered = text.render();
    assert!(rendered.contains("declare i32 @test_read_string(i64, ptr)"));
    assert!(rendered.contains("%nbout31 = alloca ptr"));
    assert!(rendered.contains("store ptr null, ptr %nbout31"));
    assert!(rendered.contains("call i32 @test_read_string(i64 %v30, ptr %nbout31)"));
    assert!(rendered.contains("%nbval31 = load ptr, ptr %nbout31"));
}

#[test]
fn lower_native_call_value_or_error_boolean() {
    let module = Module::default();
    let analysis = test_analysis(&module, HashMap::new());

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_check_flag".into(),
        parameters: vec![],
        result: ResultConvention::ValueOrError(AbiType::Boolean),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(&mut text, ValueId(40), &binding, &[], &analysis);

    let rendered = text.render();
    assert!(rendered.contains("declare i32 @test_check_flag(ptr)"));
    assert!(rendered.contains("%nbout40 = alloca i32"));
    assert!(rendered.contains("store i32 0, ptr %nbout40"));
    assert!(rendered.contains("call i32 @test_check_flag(ptr %nbout40)"));
    assert!(rendered.contains("%nbval40 = load i32, ptr %nbout40"));
    assert!(rendered.contains("%nbpay40 = zext i32 %nbval40 to i64"));
}

#[test]
fn lower_native_call_infallible_scalar_and_boolean() {
    let module = Module::default();
    let mut values = HashMap::new();
    values.insert(ValueId(50), Type::Named("Widget".into()));
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "test_is_active".into(),
        parameters: vec![],
        result: ResultConvention::Value(AbiType::Boolean),
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };

    lower_in_test(&mut text, ValueId(51), &binding, &[ValueId(50)], &analysis);

    let rendered = text.render();
    assert!(rendered.contains("declare i32 @test_is_active(i64)"));
    assert!(rendered.contains("%nbrc51 = call i32 @test_is_active(i64 %nbh51_recv)"));
    assert!(rendered.contains("%v51 = icmp ne i32 %nbrc51, 0"));
}

#[test]
fn lower_native_call_no_branch_on_library_or_member_name() {
    let mut module = Module::default();
    let module_id = bn_ir::ModuleId(42);
    module.library_modules.insert(module_id, "BNKit".into());

    let mut members = BTreeMap::new();
    members.insert(
        "Superposition.Collapse".into(),
        MemberBinding::Native(NativeBinding {
            symbol: "quantum_superposition_collapse".into(),
            parameters: vec![AbiType::Float64, AbiType::Boolean],
            result: ResultConvention::Value(AbiType::Int64),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    let table = BindingTable {
        version: 2,
        abi: None,
        archive: "libquantum.a".into(),
        members,
        ..BindingTable::default()
    };
    module
        .library_bindings
        .insert(module_id, std::sync::Arc::new(table));

    let binding = native_binding(&module, "#42.Superposition.Collapse")
        .expect("arbitrary library member resolved without name branching");

    let mut values = HashMap::new();
    values.insert(ValueId(100), Type::Float(FloatType::Float64));
    values.insert(ValueId(101), Type::Boolean);
    let analysis = test_analysis(&module, values);

    let mut text = crate::ir::LlvmModule::new();
    lower_in_test(
        &mut text,
        ValueId(102),
        binding,
        &[ValueId(100), ValueId(101)],
        &analysis,
    );

    let rendered = text.render();
    assert!(rendered.contains("declare i64 @quantum_superposition_collapse(double, i32)"));
    assert!(
        rendered
            .contains("call i64 @quantum_superposition_collapse(double %v100, i32 %nbflag102_1)")
    );
}

#[test]
fn lower_native_call_emits_the_descriptor_symbol_and_adopts_its_report() {
    let mut module = Module::default();
    let module_id = bn_ir::ModuleId(7);
    let mut members = BTreeMap::new();
    members.insert(
        "Desk.Mark".into(),
        MemberBinding::Native(NativeBinding {
            symbol: "desk_member".into(),
            parameters: vec![],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        }),
    );
    module.library_bindings.insert(
        module_id,
        std::sync::Arc::new(BindingTable {
            version: 2,
            abi: Some(0),
            archive: "libdesk.a".into(),
            members,
            ..BindingTable::default()
        }),
    );
    let analysis = test_analysis(&module, HashMap::new());
    let mut text = crate::ir::LlvmModule::new();
    let binding = NativeBinding {
        symbol: "desk_member".into(),
        parameters: vec![],
        result: ResultConvention::VoidOrError,
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };
    lower_in_test(&mut text, ValueId(3), &binding, &[], &analysis);
    let rendered = text.render();
    assert!(
        rendered
            .contains("call void @bn_abi_program_context_init(ptr %abictx3, ptr %abictx3_report)")
    );
    assert!(rendered.contains("call i32 @desk_member(ptr %abictx3)"));
    let adopt = rendered
        .find("call void @bn_abi_adopt_report(ptr %abictx3)")
        .expect("adopt");
    let take = rendered.find("call ptr @bn_rt_error_take").expect("take");
    assert!(adopt < take);
}

fn callback_binding(receiver: Receiver) -> NativeBinding {
    NativeBinding {
        symbol: "bn_sample_server_use".into(),
        receiver,
        parameters: vec![AbiType::Callback],
        result: ResultConvention::VoidOrError,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    }
}

#[test]
fn callback_arguments_supported_requires_direct_non_super_function_constant() {
    let binding = callback_binding(Receiver::Instance);
    let recv = ValueId(1);
    let cb = ValueId(2);

    let mut functions = HashMap::new();
    functions.insert(cb, "GuardFilter");
    assert!(callback_arguments_supported(
        &binding,
        &[recv, cb],
        &functions
    ));

    let empty: HashMap<ValueId, &str> = HashMap::new();
    assert!(!callback_arguments_supported(&binding, &[recv, cb], &empty));

    let mut super_fn = HashMap::new();
    super_fn.insert(cb, "@super:Base.Handle");
    assert!(!callback_arguments_supported(
        &binding,
        &[recv, cb],
        &super_fn
    ));
}
