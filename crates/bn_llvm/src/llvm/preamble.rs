// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The module preamble: string globals, runtime declarations, and the
// helper IR each emitted module needs.
#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;
use crate::ir::{
    CastOp, ICmpCond, InstSink as _, LlvmGlobal, LlvmInst as I, LlvmOperand as O, LlvmType as T,
    write_declarations,
};
pub(crate) fn emit_preamble(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    functions: &[(&Function, LoweringAnalysis<'_>)],
    runs: &super::run_exits::RunEntries,
    synchronize_prints: bool,
    needs_na: bool,
    calls_policy: bool,
) {
    let uses_arc = functions.iter().any(|(_, analysis)| analysis.uses_arc);
    // A STOP outside Start, and the `$stopping` checks after calls, share
    // two globals (0.7.md, "`STOP`").
    let may_stop = functions.iter().any(|(function, analysis)| {
        analysis
            .functions
            .values()
            .any(|name| *name == bn_ir::names::STOPPING)
            || function.kind != FunctionKind::Entry
                && function
                    .blocks
                    .iter()
                    .any(|block| matches!(block.terminator, Terminator::Stop { .. }))
    });
    let exits = super::arc_runtime::EarlyExits {
        stops: may_stop || !runs.is_empty(),
        contains: !runs.is_empty(),
    };
    super::arc_runtime::emit_stop_globals(text, exits);
    let mut uses_concat = false;
    // `Start` of a module that imports a capability calls the policy entry
    // points (`functions.rs`), which live in bn_rt.
    let mut uses_bn_rt = calls_policy;
    let mut uses_input = false;
    let mut uses_exit = false;
    let mut intrinsics = BTreeSet::new();
    for (function, analysis) in functions {
        uses_concat |= analysis.uses_string_concat;
        uses_bn_rt |= analysis.uses_bn_rt;
        uses_input |= analysis.input_count > 0;
        uses_exit |= function.kind != FunctionKind::Entry
            && (analysis.uses_bn_rt
                || function.blocks.iter().any(|block| {
                    matches!(
                        block.terminator,
                        Terminator::Stop { .. } | Terminator::Return { .. }
                    )
                }));
        for (value, string) in &analysis.strings {
            let global = string_global(&function.name, value.0);
            text.global(LlvmGlobal::string_literal(global, string, false));
        }
        analysis.constant_literals.define(text, &function.name);
        intrinsics.extend(analysis.intrinsics.iter().cloned());
    }
    if uses_input {
        emit_input_runtime(text);
    }
    text.blank();
    write_declarations(text, runtime_abi::PRINT_DECLARATIONS);
    crate::platform_stdio::emit_windows_binary_stdio_decl(text, synchronize_prints);
    if synchronize_prints {
        crate::platform_stdio::emit_stdout_lock_decls(text);
    }
    if uses_concat {
        write_declarations(text, runtime_abi::STRING_CONCAT_DECLARATIONS);
    }
    if uses_bn_rt {
        write_declarations(text, runtime_abi::BN_RT_DECLARATIONS);
    }
    if functions.iter().any(|(_, analysis)| analysis.uses_temporal) {
        write_declarations(text, runtime_abi::TEMPORAL_DECLARATIONS);
    }
    if functions
        .iter()
        .any(|(_, analysis)| analysis.uses_float_print)
    {
        write_declarations(text, runtime_abi::PRINT_FLOAT_DECLARATIONS);
    }
    if functions
        .iter()
        .any(|(_, analysis)| analysis.uses_temporal_print)
    {
        write_declarations(text, runtime_abi::PRINT_TEMPORAL_DECLARATIONS);
    }
    if needs_na || functions.iter().any(|(_, analysis)| {
            analysis.values.values().any(|ty| {
                llvm_type(ty) == Some(crate::layout::optional_float_ty())
                    || matches!(ty, Type::Alternative(types) if string_na_or_error(types) || scalar_na_or_error(types) || error_or_na(types))
                    || general_alternative(ty).is_some_and(|members| members.contains(&Type::NotAvailable))
            })
        })
    {
        text.global(LlvmGlobal::string_literal(".bn_na", "NA", false));
    }
    if functions.iter().any(|(function, analysis)| {
        analysis.values.values().any(|ty| {
            matches!(ty, Type::Alternative(types) if void_or_error(types))
                || general_alternative(ty).is_some_and(|members| members.contains(&Type::Null))
        }) || prints_null(function, analysis)
    }) {
        text.global(LlvmGlobal::text(".bn_null", "NULL", false));
    }
    if functions
        .iter()
        .any(|(_, analysis)| analysis.uses_string_ops)
    {
        write_declarations(text, runtime_abi::STRING_OPS_DECLARATIONS);
    }
    if functions.iter().any(|(_, analysis)| analysis.uses_heap) {
        if !uses_concat {
            write_declarations(text, runtime_abi::HEAP_COPY_DECLARATIONS);
        }
        write_declarations(text, &[&runtime_abi::CALLOC]);
        // INPUT no longer declares `free` itself. The object ARC glue,
        // emitted for a STRING buffer release, still calls it.
        if !uses_input || uses_arc {
            write_declarations(text, &[&runtime_abi::FREE]);
        }
    }
    crate::native_call::emit_library_owners(text, module);
    let static_state = super::statics::StaticState::collect(module);
    static_state.emit(text, module);
    let mut class_names = BTreeSet::new();
    let mut binding_tables = module.library_bindings.iter().collect::<Vec<_>>();
    binding_tables.sort_by_key(|(module_id, _)| module_id.0);
    for (module_id, table) in binding_tables {
        for handle_name in table.handles.keys() {
            class_names.insert(format!("#{}.{handle_name}", module_id.0));
        }
    }
    for class in module
        .class_model
        .interfaces
        .keys()
        .chain(module.class_model.bases.keys())
    {
        class_names.insert(class.clone());
    }
    // A header names a base class while its constructor or destructor runs
    // on an object of a subclass (`calls::emit_lifecycle_call`).
    class_names.extend(module.class_model.bases.values().cloned());
    for (function, _) in functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Instruction::Allocate { type_name, ty, .. } = instruction
                    && !matches!(ty, Type::Pointer { .. })
                {
                    class_names.insert(type_name.clone());
                }
            }
        }
        if let Some((class, method)) = function.name.rsplit_once('.')
            && !method.starts_with('$')
            && method != "CONSTRUCTOR"
            && method != "DESTRUCTOR"
        {
            class_names.insert(class.rsplit('.').next().unwrap_or(class).to_string());
            class_names.insert(class.to_string());
        }
    }
    // The classes `NEW` creates: the destruction dispatches on them, and
    // their destructors and field releases are emitted.
    let allocated = if uses_arc {
        functions
            .iter()
            .flat_map(|(function, _)| &function.blocks)
            .flat_map(|block| &block.instructions)
            .filter_map(|instruction| match instruction {
                Instruction::Allocate { type_name, ty, .. } if is_class_type(module, ty) => {
                    Some(type_name.clone())
                }
                _ => None,
            })
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };
    for (function, _) in functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Instruction::Allocate {
                    ty: Type::Pointer { element, .. },
                    ..
                } = instruction
                {
                    class_names.insert(crate::type_names::region_element_label(element));
                }
            }
        }
    }
    let string_region = super::region_runtime::STRING_REGION;
    let string_regions = class_names.contains(string_region);
    if uses_arc {
        super::arc_runtime::emit_glue(text, module, &allocated, string_regions, exits);
    } else {
        super::arc_runtime::emit_witness_glue(text, module);
    }
    let emitted = functions
        .iter()
        .map(|(function, _)| function.name.as_str())
        .collect::<BTreeSet<_>>();
    let destroyed = super::arc_runtime::destroyed_classes(module, &allocated);
    if string_regions {
        super::region_runtime::emit_drop(text);
    }
    for class in &class_names {
        let destroy = (destroyed.contains(class.as_str()) || class == string_region)
            .then(|| super::arc_runtime::drop_symbol(class));
        super::vtables::emit_descriptor(text, module, class, &emitted, destroy.as_deref());
    }
    if uses_arc
        || uses_exit
        || functions.iter().any(|(function, _)| {
            function.blocks.iter().any(|block| {
                block.instructions.iter().any(|instruction| {
                matches!(instruction, Instruction::Member { member, .. } if member.owner != "Error")
                    || matches!(instruction, Instruction::Release { .. })
            })
            })
        })
    {
        write_declarations(text, &[&runtime_abi::EXIT]);
    }
    let intrinsics: Vec<&dyn crate::ir::Declaration> = intrinsics
        .iter()
        .map(|intrinsic| -> &dyn crate::ir::Declaration { intrinsic })
        .collect();
    write_declarations(text, &intrinsics);
    if !runs.tasks.is_empty() {
        write_declarations(
            text,
            &[&runtime_abi::TASK_COPY_ENTER, &runtime_abi::TASK_COPY_LEAVE],
        );
    }
    if !runs.callbacks.is_empty() {
        write_declarations(
            text,
            &[
                &runtime_abi::CALLBACK_COPY_ENTER,
                &runtime_abi::CALLBACK_COPY_LEAVE,
            ],
        );
        if !static_state.is_empty() {
            write_declarations(
                text,
                &[
                    &runtime_abi::CALLBACK_COPY_STATICS,
                    &runtime_abi::LLVM_MEMCPY_P0_P0_I64,
                ],
            );
            static_state.emit_exchange(text);
        }
    }
    if !runs.is_empty() {
        write_declarations(
            text,
            &[
                &runtime_abi::ERROR_FIELD,
                &runtime_abi::STR_RETAIN,
                &runtime_abi::STR_RELEASE,
                &runtime_abi::RUN_ENTER,
                &runtime_abi::RUN_LEAVE,
                &runtime_abi::RUN_ENDED,
                &runtime_abi::TASK_FAILED,
            ],
        );
    }
    let copy_end = if runs.is_empty() {
        None
    } else {
        Some(super::copy_end::CopyEnd::emit(
            text, module, functions, uses_arc,
        ))
    };
    if may_stop && !runs.is_empty() {
        write_declarations(text, &[&runtime_abi::TASK_STOPPED]);
    }
    for task in &runs.tasks {
        let Some((task_fn, _)) = functions
            .iter()
            .find(|(function, _)| function.name == *task)
        else {
            continue;
        };
        let symbol = super::frame_guard::symbol(task);
        let wrapper = dispatch_trampoline_symbol(task);
        emit_trampoline(
            text,
            module,
            task_fn,
            &symbol,
            &wrapper,
            may_stop,
            RunKind::Task,
            &static_state,
            copy_end.as_ref(),
        );
    }
    for callback in &runs.callbacks {
        let Some((cb_fn, _)) = functions
            .iter()
            .find(|(function, _)| function.name == *callback)
        else {
            continue;
        };
        let symbol = super::frame_guard::symbol(callback);
        let wrapper = super::functions::callback_trampoline_symbol(callback);
        emit_trampoline(
            text,
            module,
            cb_fn,
            &symbol,
            &wrapper,
            may_stop,
            RunKind::Callback,
            &static_state,
            copy_end.as_ref(),
        );
    }
    let _ = uses_exit;
}

/// Whether `function` prints a `NULL` value (a narrowed `NULL`), whose text
/// is `@.bn_null`.
fn prints_null(function: &Function, analysis: &LoweringAnalysis<'_>) -> bool {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(instruction, Instruction::Print { values, .. }
            if values.iter().any(|value| {
                fn has_null(ty: &Type) -> bool {
                    match ty {
                        Type::Null => true,
                        Type::Vector { element, .. } => has_null(element),
                        Type::Alternative(types) => types.iter().any(has_null),
                        _ => false,
                    }
                }
                analysis.values.get(value).is_some_and(has_null)
            }))
        })
}

/// Who calls the function of a trampoline, which begins the program copy it
/// runs in (`0.7.md`, "Isolation and conformance").
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunKind {
    /// A task: its library objects come from the context `bn_rt_task_share`
    /// built, and an `AWAIT` forwards its output.
    Task,
    /// A library callback: it may run on its caller's thread, whose `STATIC`
    /// fields are put back when it ends.
    Callback,
}

/// The `bn_rt` dispatch trampoline of an async task: unpacks the
/// `BnCallbackValue` argument cells, calls the task, and writes its result
/// (`kind` at field 0, the payload at field 2) or its `Error` (`code` at
/// field 0, `message` at field 1). Each run starts on its own fresh copy of
/// the `STATIC` fields (`statics.rs`) and of the library objects among its
/// arguments.
#[allow(clippy::too_many_arguments)]
fn emit_trampoline(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    task_fn: &Function,
    symbol: &str,
    wrapper: &str,
    may_stop: bool,
    kind: RunKind,
    statics: &super::statics::StaticState,
    copy_end: Option<&super::copy_end::CopyEnd>,
) {
    let ret = match &task_fn.return_type {
        Type::Alternative(alternatives) if integer_or_error(alternatives) => T::I32,
        Type::Alternative(alternatives) if float_or_error(alternatives) => T::Double,
        Type::Alternative(alternatives) if string_or_error(alternatives) => T::Ptr,
        Type::Alternative(alternatives) if boolean_or_error(alternatives) => T::I1,
        _ => function_return_llvm(&task_fn.return_type).unwrap_or(T::Void),
    };
    let params = ["context", "arguments", "argument_count", "result", "error"]
        .into_iter()
        .map(|name| {
            let ty = if name == "argument_count" {
                T::I32
            } else {
                T::Ptr
            };
            (ty, name.to_string())
        })
        .collect();
    text.blank();
    text.begin_function(crate::ir::LlvmFunction::new_definition(
        wrapper,
        T::I32,
        params,
    ));
    if kind == RunKind::Task && module.is_library_body(task_fn) {
        write_declarations(text, &[&runtime_abi::LIBRARY_TASK_ENTER]);
        text.emit(runtime_abi::LIBRARY_TASK_ENTER.call([O::reg("context")]));
    } else {
        text.emit(runtime_abi::RUN_ENTER.call([]));
    }
    match kind {
        RunKind::Task => text.assign("dispatch_copy_token", runtime_abi::TASK_COPY_ENTER.call([])),
        RunKind::Callback => emit_callback_copy(text, statics),
    }
    if !statics.is_empty() {
        text.emit(super::statics::reset_call());
    }
    let is_task_handle = arc_ops::library_ownership::is_counted_library_handle(
        module,
        &task_fn.return_type,
    ) || matches!(&task_fn.return_type, Type::Alternative(alternatives)
    if alternatives.iter().any(|ty| match ty {
        Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. } => dispatch_handle_name(name),
        Type::Named(name) | Type::TypeName(name) => dispatch_handle_name(name) || dispatch_handle_name(name.rsplit('.').next().unwrap_or(name)),
        _ => false,
    }));
    let is_task_datetime = matches!(&task_fn.return_type, Type::Alternative(alternatives)
        if alternatives.iter().any(|ty| matches!(ty, Type::Named(name) | Type::TypeName(name) if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP"))));
    let aggregate_return = matches!(&task_fn.return_type, Type::Alternative(alternatives)
        if void_or_error(alternatives)
            || integer_or_error(alternatives)
            || float_or_error(alternatives)
            || string_or_error(alternatives)
            || boolean_or_error(alternatives)
            || is_task_handle
            || is_task_datetime);
    let r = |name: &str| O::reg(name.to_string());
    let mut dispatch_arguments = Vec::new();
    for (index, parameter) in task_fn.parameters.iter().enumerate() {
        let parameter_ty = &parameter.ty;
        let llvm_ty = llvm_type(parameter_ty).expect("validated dispatch parameter type");
        let payload = O::reg(format!("dispatch_arg_payload{index}"));
        let raw = O::reg(format!("dispatch_arg_raw{index}"));
        let arg = format!("dispatch_arg{index}");
        let offset = vec![(T::I64, O::uint(index as u64)), (T::I32, O::int(2))];
        text.assign(
            payload.to_string(),
            I::gep(crate::layout::callback_value_ty(), r("arguments"), offset),
        );
        let load_raw = |text: &mut crate::ir::LlvmModule, ty: T| {
            text.assign(raw.to_string(), I::load(ty, payload.clone()));
        };
        let is_handle = arc_ops::library_ownership::is_counted_library_handle(module, parameter_ty)
            || match parameter_ty {
                Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. } => {
                    dispatch_handle_name(name)
                }
                Type::Named(name) | Type::TypeName(name) => {
                    dispatch_handle_name(name)
                        || dispatch_handle_name(name.rsplit('.').next().unwrap_or(name))
                }
                _ => false,
            };
        let is_date_time = matches!(
            parameter_ty,
            Type::Named(name) | Type::TypeName(name) if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP")
        );
        if is_handle {
            match kind {
                RunKind::Task => {
                    write_declarations(text, &[&runtime_abi::TASK_ADOPT]);
                    let shared = vec![(T::Ptr, r("context")), (T::I32, O::uint(index as u64))];
                    let adopt = I::call(T::I64, runtime_abi::TASK_ADOPT.name, shared);
                    text.assign(raw.to_string(), adopt);
                }
                RunKind::Callback => {
                    write_declarations(text, &[&runtime_abi::CALLBACK_ADOPT]);
                    let passed = format!("{raw}_passed").trim_start_matches('%').to_owned();
                    text.assign(&passed, I::load(T::I64, payload.clone()));
                    let own = runtime_abi::CALLBACK_ADOPT.call([
                        r("dispatch_copy_token"),
                        O::uint(index as u64),
                        r(&passed),
                    ]);
                    text.assign(raw.to_string(), own);
                }
            }
            if llvm_ty == T::Ptr {
                if let Some(class_name) =
                    crate::type_names::boxed_library_handle_class(module, parameter_ty)
                {
                    arc_ops::library_ownership::emit_box_library_handle(
                        text,
                        &class_name,
                        raw.clone(),
                        &arg,
                    );
                } else {
                    text.assign(&arg, I::cast(CastOp::IntToPtr, T::I64, raw.clone(), T::Ptr));
                }
            } else {
                let head = I::insert(
                    crate::layout::handle_result_ty(),
                    O::undef(),
                    T::I1,
                    O::bool(false),
                    0,
                );
                text.assign(format!("dispatch_handle_agg0_{index}"), head);
                let null = I::insert(
                    crate::layout::handle_result_ty(),
                    O::reg(format!("dispatch_handle_agg0_{index}")),
                    T::Ptr,
                    O::null(),
                    1,
                );
                text.assign(format!("dispatch_handle_agg1_{index}"), null);
                let handle = I::insert(
                    crate::layout::handle_result_ty(),
                    O::reg(format!("dispatch_handle_agg1_{index}")),
                    T::I64,
                    raw.clone(),
                    2,
                );
                text.assign(&arg, handle);
            }
        } else if is_date_time {
            if llvm_ty == T::I32 {
                load_raw(text, T::I64);
                let narrow = I::cast(CastOp::Trunc, T::I64, raw.clone(), T::I32);
                text.assign(&arg, narrow);
            } else {
                text.assign(&arg, I::load(T::I64, payload));
            }
        } else {
            match parameter_ty {
                Type::Boolean => {
                    load_raw(text, T::I64);
                    text.assign(&arg, I::icmp(ICmpCond::Ne, T::I64, raw.clone(), O::int(0)));
                }
                Type::Integer(_) if llvm_ty == T::I64 => {
                    text.assign(&arg, I::load(T::I64, payload));
                }
                Type::Integer(_) => {
                    load_raw(text, T::I64);
                    let narrow = I::cast(CastOp::Trunc, T::I64, raw.clone(), llvm_ty.clone());
                    text.assign(&arg, narrow);
                }
                Type::Float(_) if llvm_ty == T::Float => {
                    load_raw(text, T::Double);
                    text.assign(
                        &arg,
                        I::cast(CastOp::FPTrunc, T::Double, raw.clone(), T::Float),
                    );
                }
                Type::Float(_) => text.assign(&arg, I::load(T::Double, payload)),
                Type::String => text.assign(&arg, I::load(T::Ptr, payload)),
                _ => unreachable!("validated dispatch parameter type"),
            }
        }
        dispatch_arguments.push((llvm_ty, O::reg(arg)));
    }
    // Every way out of the trampoline ends the run, last of all.
    let leave = |text: &mut crate::ir::LlvmModule| {
        if let Some(copy_end) = copy_end {
            copy_end.call(text);
        }
        let token = O::reg("dispatch_copy_token");
        match kind {
            RunKind::Task => text.emit(runtime_abi::TASK_COPY_LEAVE.call([token])),
            RunKind::Callback => {
                if !statics.is_empty() {
                    text.emit(super::statics::restore_call(O::reg("statics_kept")));
                }
                text.emit(runtime_abi::CALLBACK_COPY_LEAVE.call([token]));
            }
        }
        text.emit(runtime_abi::RUN_LEAVE.call([]));
    };
    let stop_check = |text: &mut crate::ir::LlvmModule| {
        super::run_exits::emit_trampoline_check(text, &leave);
        if may_stop {
            super::arc_runtime::stop_task_check(text, &leave);
        }
    };
    let store = |text: &mut crate::ir::LlvmModule, ty: T, value: O, slot: O| {
        text.emit(I::store(ty, value, slot));
    };
    if ret == T::Void {
        text.emit(I::call(T::Void, symbol, dispatch_arguments));
        stop_check(text);
    } else if !aggregate_return {
        // A function that returns `T` alone always succeeds.
        assert!(
            task_fn.return_type.is_task_result(),
            "validated ASYNC return type"
        );
        text.assign(
            "dispatch_raw",
            I::call(ret.clone(), symbol, dispatch_arguments),
        );
        stop_check(text);
        emit_plain_result(text, &ret);
    } else {
        let aggregate = function_return_llvm(&task_fn.return_type).unwrap_or_else(|| ret.clone());
        let field = |index| I::extract(aggregate.clone(), r("dispatch_raw"), index);
        text.assign(
            "dispatch_raw",
            I::call(aggregate.clone(), symbol, dispatch_arguments),
        );
        stop_check(text);
        text.assign("dispatch_is_error", field(0));
        text.emit(I::CondBr {
            cond: r("dispatch_is_error"),
            true_dest: "dispatch_error".into(),
            false_dest: "dispatch_success".into(),
        });
        text.label("dispatch_error");
        let error_ty = crate::layout::callback_error_ty();
        store(text, error_ty.clone(), O::zero_initializer(), r("error"));
        text.assign("dispatch_error_record", field(1));
        // The C ABI error field of each text and its `bn_rt_error_field` index.
        // The receiver owns one reference to each.
        for (name, slot, record_field) in [
            ("message", 1, 0),
            ("domain", 3, 3),
            ("operation", 4, 1),
            ("cause", 5, 2),
        ] {
            let value = format!("dispatch_error_{name}");
            text.assign(
                &value,
                I::call(
                    T::Ptr,
                    runtime_abi::ERROR_FIELD.name,
                    vec![
                        (T::Ptr, r("dispatch_error_record")),
                        (T::I32, O::int(record_field)),
                    ],
                ),
            );
            text.emit(I::call(
                T::I32,
                runtime_abi::STR_RETAIN.name,
                vec![(T::Ptr, r(&value))],
            ));
            let address = format!("{value}_slot");
            text.assign(
                &address,
                I::gep(
                    error_ty.clone(),
                    r("error"),
                    vec![(T::I64, O::int(0)), (T::I32, O::int(slot))],
                ),
            );
            store(text, T::Ptr, r(&value), r(&address));
        }
        text.emit(I::call(
            T::I32,
            runtime_abi::STR_RELEASE.name,
            vec![(T::Ptr, r("dispatch_error_record"))],
        ));
        text.assign("dispatch_error_code64", field(2));
        let code = I::cast(CastOp::Trunc, T::I64, r("dispatch_error_code64"), T::I32);
        text.assign("dispatch_error_code", code);
        store(text, T::I32, r("dispatch_error_code"), r("error"));
        leave(text);
        text.emit(I::Ret {
            val: Some((T::I32, O::int(1))),
        });
        text.label("dispatch_success");
        let result_ty = crate::layout::callback_value_ty();
        store(text, result_ty.clone(), O::zero_initializer(), r("result"));
        let kind = match ret {
            T::Double => 3,
            T::Ptr => 4,
            T::I1 => 1,
            _ if matches!(&task_fn.return_type, Type::Alternative(alternatives) if void_or_error(alternatives)) => {
                0
            }
            _ if is_task_handle => 6,
            _ => 2,
        };
        store(text, T::I32, O::int(kind), r("result"));
        text.assign("dispatch_value", field(2));
        text.assign(
            "dispatch_payload",
            I::gep(
                result_ty,
                r("result"),
                vec![(T::I64, O::int(0)), (T::I32, O::int(2))],
            ),
        );
        let payload = r("dispatch_payload");
        if kind == 0 {
            store(text, T::I64, O::int(0), payload);
        } else if ret == T::Ptr {
            text.assign("dispatch_string", field(1));
            store(text, T::Ptr, r("dispatch_string"), payload);
        } else if ret == T::I1 {
            text.assign("dispatch_bool64", field(2));
            store(text, T::I64, r("dispatch_bool64"), payload);
        } else if ret == T::Double {
            let float = I::cast(CastOp::BitCast, T::I64, r("dispatch_value"), T::Double);
            text.assign("dispatch_float", float);
            store(text, T::Double, r("dispatch_float"), payload);
        } else {
            store(text, T::I64, r("dispatch_value"), payload);
        }
    }
    leave(text);
    text.emit(I::Ret {
        val: Some((T::I32, O::int(0))),
    });
    text.end_function();
}

/// Writes `dispatch_raw`, a task result of type `T` without `OR Error`, to the
/// result cell of the trampoline.
fn emit_plain_result(text: &mut crate::ir::LlvmModule, ret: &T) {
    let raw = O::reg("dispatch_raw");
    let (kind, wide) = match ret {
        T::I1 => (1, Some(CastOp::ZExt)),
        T::Double => (3, None),
        T::Ptr => (4, None),
        _ => (2, Some(CastOp::SExt)),
    };
    let cell = crate::layout::callback_value_ty();
    text.emit(I::store(
        cell.clone(),
        O::zero_initializer(),
        O::reg("result"),
    ));
    text.emit(I::store(T::I32, O::int(kind), O::reg("result")));
    text.assign(
        "dispatch_payload",
        I::gep(
            cell,
            O::reg("result"),
            vec![(T::I64, O::int(0)), (T::I32, O::int(2))],
        ),
    );
    let (ty, value) = if let Some(cast) = wide {
        text.assign("dispatch_value", I::cast(cast, ret.clone(), raw, T::I64));
        (T::I64, O::reg("dispatch_value"))
    } else {
        (ret.clone(), raw)
    };
    text.emit(I::store(ty, value, O::reg("dispatch_payload")));
}

/// Begins the program copy of a callback and sets its caller's `STATIC` fields
/// aside; a copy that cannot begin fails the callback.
fn emit_callback_copy(text: &mut crate::ir::LlvmModule, statics: &super::statics::StaticState) {
    let r = |name: &str| O::reg(name);
    let bytes = statics.emit_block_bytes(text);
    text.assign(
        "dispatch_copy_token",
        runtime_abi::CALLBACK_COPY_ENTER.call([r("arguments"), r("argument_count"), bytes]),
    );
    text.assign(
        "copy_refused",
        I::icmp(ICmpCond::Eq, T::Ptr, r("dispatch_copy_token"), O::null()),
    );
    text.emit(I::cond_br(r("copy_refused"), "copy_missing", "copy_begun"));
    text.label("copy_missing");
    text.emit(runtime_abi::RUN_LEAVE.call([]));
    text.emit(I::Ret {
        val: Some((T::I32, O::int(1))),
    });
    text.label("copy_begun");
    if !statics.is_empty() {
        text.assign(
            "statics_kept",
            runtime_abi::CALLBACK_COPY_STATICS.call([r("dispatch_copy_token")]),
        );
        text.emit(super::statics::save_call(r("statics_kept")));
    }
}

pub(crate) const HOST_ARGC_GLOBAL: &str = ".bn_argc";
pub(crate) const HOST_ARGV_GLOBAL: &str = ".bn_argv";

/// The first lines of every module: the source banner and the string
/// constants `PRINT`, `ASC` and `CHAR` read (texts from `bn_diag::trap_texts`).
pub(crate) fn emit_module_header(text: &mut crate::ir::LlvmModule) {
    use crate::ir::{Linkage, LlvmGlobal, LlvmOperand, LlvmType};
    text.comment(super::debug_info::PRODUCER);
    let shared = [
        (".bn_fmt_int", "%lld"),
        (".bn_fmt_uint", "%llu"),
        (".bn_fmt_float", "%.17g"),
        (".bn_fmt_str", "%s"),
        (".bn_fmt_error", "Error(%lld, %s)"),
    ];
    for (name, value) in shared {
        text.global(LlvmGlobal::text(name, value, true));
    }
    for (name, value) in [
        (".bn_true", "TRUE"),
        (".bn_false", "FALSE"),
        (".bn_empty", ""),
        (".bn_utc", "UTC"),
        (".bn_any_addr", bn_catalog::net::ENDPOINT_DEFAULT_ADDRESS),
        (".bn_asc_error", bn_diag::trap_texts::ASC_EMPTY_STRING),
        (".bn_char_error", bn_diag::trap_texts::CHAR_NOT_UNICODE),
        (".bn_asc_operation", bn_core_text::builtin::asc_operation()),
        (
            ".bn_char_operation",
            bn_core_text::builtin::char_operation(),
        ),
    ] {
        text.global(LlvmGlobal::string_literal(name, value, true));
    }
    text.global(LlvmGlobal::string_literal(".bn_eof", "EOF", false));
    let private =
        |name: &str, ty, init| LlvmGlobal::variable(name, ty, init).with_linkage(Linkage::Private);
    text.global(private(
        HOST_ARGC_GLOBAL,
        LlvmType::I32,
        LlvmOperand::int(0),
    ));
    text.global(private(
        HOST_ARGV_GLOBAL,
        LlvmType::Ptr,
        LlvmOperand::null(),
    ));
}
