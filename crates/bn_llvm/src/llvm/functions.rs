// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// One emitted LLVM function per BN function: symbols, reachability,
// support validation, the function body, and its trap blocks.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::{InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::vector_ty;
use std::collections::HashSet;

pub(crate) fn dispatch_trampoline_symbol(name: &str) -> String {
    format!("bn_async_trampoline_{}", llvm_function_symbol(name))
}

pub(crate) fn callback_trampoline_symbol(name: &str) -> String {
    format!("bn_cb_trampoline_{}", llvm_function_symbol(name))
}

pub(crate) fn analyze_reachable<'a>(
    module: &'a Module,
    start: &'a Function,
) -> Result<Vec<(&'a Function, LoweringAnalysis<'a>)>, LoweringError> {
    let module_functions = module
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    let mut analyzed = HashMap::<&str, LoweringAnalysis<'a>>::new();
    let mut stack = vec![start];
    while let Some(function) = stack.pop() {
        if analyzed.contains_key(function.name.as_str()) {
            continue;
        }
        if function.kind != FunctionKind::Entry {
            validate_user_function(function)?;
        }
        let analysis = analyze_function(module, function, &module_functions)?;
        for block in &function.blocks {
            for instruction in &block.instructions {
                match instruction {
                    Instruction::Constant {
                        value: Constant::Function(name),
                        ..
                    } => {
                        if let Some(callee_fn) = module
                            .functions
                            .iter()
                            .find(|candidate| candidate.name == *name)
                        {
                            stack.push(callee_fn);
                        }
                    }
                    Instruction::Call { callee, .. } => {
                        if let Some(name) = analysis.functions.get(callee).copied() {
                            let resolved = name.strip_prefix("@super:").unwrap_or(name);
                            if let Some(callee_fn) = module
                                .functions
                                .iter()
                                .find(|candidate| candidate.name == resolved)
                            {
                                stack.push(callee_fn);
                            }
                            // Virtual call sites may need every override of the method.
                            if let Some(method) = resolved.rsplit('.').next() {
                                for candidate in &module.functions {
                                    if candidate.name.ends_with(&format!(".{method}"))
                                        && !candidate.name.contains('$')
                                    {
                                        stack.push(candidate);
                                    }
                                }
                            }
                        }
                    }
                    Instruction::Release {
                        destructor: Some(destructor),
                        ..
                    } => {
                        if let Some(destructor_fn) = module
                            .functions
                            .iter()
                            .find(|candidate| candidate.name == *destructor)
                        {
                            stack.push(destructor_fn);
                        }
                    }
                    Instruction::DispatchSubmit { task, .. } => {
                        if let Some(name) = analysis.functions.get(task).copied()
                            && let Some(callee_fn) = module
                                .functions
                                .iter()
                                .find(|candidate| candidate.name == name)
                        {
                            stack.push(callee_fn);
                        }
                    }
                    // The destruction of an allocated object runs its
                    // destructor and its field release (`arc_runtime`).
                    Instruction::Allocate { type_name, .. } => {
                        for kind in [FunctionKind::Destructor, FunctionKind::ReleaseFields] {
                            if let Some(function) = module.function_of_kind(kind, type_name) {
                                stack.push(function);
                            }
                        }
                    }
                    // Each `STRUCT` element runs its own default.
                    Instruction::Default {
                        ty: Type::Vector { element, .. },
                        ..
                    } => {
                        if let Some(owner) = struct_owner(module, element)
                            && let Some(default) =
                                module.function_of_kind(FunctionKind::Default, &owner)
                        {
                            stack.push(default);
                        }
                    }
                    Instruction::EnsureClass { class, .. } => {
                        if let Some(init_fn) = module.function_of_kind(FunctionKind::Init, class) {
                            stack.push(init_fn);
                        }
                    }
                    _ => {}
                }
            }
        }
        analyzed.insert(function.name.as_str(), analysis);
    }
    let mut ordered = Vec::new();
    for function in &module.functions {
        if let Some(analysis) = analyzed.remove(function.name.as_str()) {
            ordered.push((function, analysis));
        }
    }
    Ok(ordered)
}

fn validate_user_function(function: &Function) -> Result<(), LoweringError> {
    if function_return_llvm(&function.return_type).is_none() {
        return Err(LoweringError::unplaced(
            bn_diag::DiagId::TARGET_UNSUPPORTED_TYPE,
            bn_catalog::fill(
                "llvm",
                "function.return.unsupported",
                &[
                    ("name", &function.name),
                    ("type", &crate::display_type(&function.return_type)),
                ],
            ),
        ));
    }
    Ok(())
}

pub(crate) fn emit_function(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    analysis: &LoweringAnalysis<'_>,
    frame: Option<&super::run_exits::FrameOwnership<'_>>,
    policy: &crate::CompiledPolicy,
    debug: bool,
) -> Result<(), String> {
    let is_start = function.kind == FunctionKind::Entry;
    // Hash maps iterate in a random order; slots, allocas and flags follow
    // id order so the same program always lowers to the same LLVM text.
    let mut symbols = analysis.symbols.iter().collect::<Vec<_>>();
    symbols.sort_by_key(|(symbol, _)| symbol.0);
    let symbol_names = symbols
        .iter()
        .enumerate()
        .map(|(index, (symbol, _))| (**symbol, index))
        .collect::<HashMap<_, _>>();
    if debug {
        mark_function(text, function.span, &function.name);
    }
    if is_start {
        let params = vec![(T::I32, "argc".to_string()), (T::Ptr, "argv".to_string())];
        let main = crate::ir::LlvmFunction::new_definition("main", T::I32, params);
        text.blank();
        text.begin_function(main);
    } else {
        emit_user_signature(text, function, analysis);
    }
    let mut state = EmissionState {
        print_count: 0,
        input_cleanup_count: 0,
        continuation_count: 0,
        control_flow: control_flow::EmittedControlFlow::default(),
        md_temp: 0,
        needs_numeric_overflow_trap: false,
        needs_bn_rt_trap: false,
        span: Span::unknown(),
        is_start,
        synchronize_prints: true,
        library_body: module.library_body_name(function),
        has_library_destructors: module.functions.iter().any(|function| {
            function.kind == FunctionKind::Destructor && module.is_library_body(function)
        }),
        return_llvm: if is_start {
            T::I32
        } else {
            function_return_llvm(&function.return_type).expect("validated return type")
        },
        next_synthetic_value: first_unused_value(function, analysis.values.keys().copied()),
        contains_runs: frame.is_some(),
        leaves_run: false,
        element_storages: Vec::new(),
    };
    // `Start` never runs in a task: its exits end the program.
    let frame = frame.filter(|_| !is_start);
    let reachable_blocks = reachable_block_ids(function);
    for block in &function.blocks {
        if !reachable_blocks.contains(&block.id.0) {
            continue;
        }
        state.control_flow.label(text, format!("b{}", block.id.0));
        if block.id == function.entry {
            if is_start {
                // The globals start zeroed; the reset links vector rows and
                // `STRUCT` blocks of this thread (`statics.rs`).
                if !super::statics::StaticState::collect(module).is_empty() {
                    text.emit(super::statics::reset_call());
                }
                text.emit(I::store(
                    T::I32,
                    O::reg("argc"),
                    O::global(super::preamble::HOST_ARGC_GLOBAL),
                ));
                text.emit(I::store(
                    T::Ptr,
                    O::reg("argv"),
                    O::global(super::preamble::HOST_ARGV_GLOBAL),
                ));
                crate::platform_stdio::emit_windows_binary_stdio(text, true);
                // Every native program applies the environment policy, so a
                // malformed input stops it (CONFIG_INVALID, exit 2) as it
                // stops `bni`, imports or not (0.7.md).
                let ceiling = bn_ir::capability_ceiling(module).bits();
                let args = vec![
                    (T::I32, O::uint(u64::from(bn_capability::POLICY_VERSION))),
                    (T::I64, O::uint(ceiling)),
                ];
                let init = I::call(T::I32, "bn_rt_policy_init", args);
                text.assign("bn_policy_status", init);
                let status = vec![(T::I32, O::reg("bn_policy_status"))];
                text.emit(I::call(T::Void, "bn_rt_policy_check", status));
                if policy.sandboxed {
                    let sandbox = I::call(T::I32, "bn_rt_policy_filesystem_sandboxed", vec![]);
                    text.assign("bn_sandbox_status", sandbox);
                    text.emit(I::call(
                        T::Void,
                        "bn_rt_policy_check",
                        vec![(T::I32, O::reg("bn_sandbox_status"))],
                    ));
                    // Read roots (mode 0) come first, then write roots (mode 1).
                    let modes = policy
                        .read_roots
                        .iter()
                        .map(|_| 0)
                        .chain(policy.write_roots.iter().map(|_| 1));
                    for (index, mode) in modes.enumerate() {
                        let root = O::global(format!(".bn_policy_root{index}"));
                        let args = vec![(T::I32, O::int(mode)), (T::Ptr, root)];
                        let root_status = format!("bn_root_status{index}");
                        text.assign(
                            &root_status,
                            I::call(T::I32, crate::POLICY_FILESYSTEM_ROOT_SYMBOL, args),
                        );
                        text.emit(I::call(
                            T::Void,
                            "bn_rt_policy_check",
                            vec![(T::I32, O::reg(root_status))],
                        ));
                    }
                }
                if policy.dynamic_libraries {
                    text.emit(I::call(
                        T::Void,
                        super::dynamic_providers::DYN_INIT_FN,
                        Vec::new(),
                    ));
                }
            }
            // Each call site receives a vector result into storage of its own.
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                if let Instruction::Call {
                    destination, ty, ..
                } = instruction
                {
                    let name = format!("vret{}", destination.0);
                    if crate::alternative_vectors::has_member(ty)
                        && crate::alternative_structs::member(module, ty).is_none()
                    {
                        crate::alternative_vectors::reserve(text, module, ty, &name, &mut state);
                    } else if let Some((array, _)) = vectors::fixed_vector_array(ty)
                        && !struct_elements::reserve(text, module, &name, ty, &mut state)
                    {
                        text.assign(name, I::alloca(array));
                    }
                }
                struct_elements::reserve_instruction(text, module, instruction, &mut state);
            }
            // Vector literals reserve storage at function entry so loops do not grow the stack.
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                if let Instruction::Vector {
                    destination,
                    ty:
                        Type::Vector {
                            element,
                            dimensions,
                        },
                    ..
                } = instruction
                {
                    let stored_type = if dimensions.len() == 1 {
                        element.as_ref().clone()
                    } else {
                        Type::Vector {
                            element: element.clone(),
                            dimensions: dimensions[1..].to_vec(),
                        }
                    };
                    if struct_owner(module, &stored_type).is_none()
                        && let Some(elem) = llvm_type(&stored_type)
                    {
                        let len = u32::try_from(dimensions[0]).unwrap_or(0);
                        let array = T::Array(len as usize, Box::new(elem));
                        text.assign(format!("vecdata{}", destination.0), I::alloca(array));
                    }
                }
            }
            for &(symbol, ty) in &symbols {
                let llvm_ty = llvm_type(ty).expect("validated alloca type");
                let slot = O::reg(format!("s{}", symbol_names[symbol]));
                text.assign(slot.to_string(), I::alloca(llvm_ty.clone()));
                if frame.is_some_and(|frame| frame.releases(*symbol)) {
                    text.emit(I::store(llvm_ty.clone(), arc_ops::zero(ty), slot.clone()));
                }
                if let Some(owner) = crate::alternative_structs::storage_owner(module, ty) {
                    // Fixed storage of a STRUCT binding: every Store copies into
                    // it (`emission1.rs`), so the value lives until the return.
                    let bytes = usize::try_from(class_instance_bytes(module, &owner))
                        .map_err(|error| error.to_string())?;
                    let slot_name = format!("structslot{}", symbol_names[symbol]);
                    let block = T::Array(bytes, Box::new(T::I8));
                    text.assign(slot_name.clone(), I::alloca(block.clone()));
                    vectors::emit_zero(text, &block, O::reg(slot_name));
                }
                vectors::emit_vector_storage(
                    text,
                    module,
                    symbol_names[symbol],
                    ty,
                    arc_ops::holds_references(module, ty),
                    &mut state,
                );
                if (matches!(ty, Type::Alternative(types) if types.iter().any(|item| matches!(item, Type::Null)))
                    || is_class_type(module, ty))
                    && llvm_ty == T::Ptr
                {
                    text.emit(I::store(T::Ptr, O::null(), slot.clone()));
                }
                if general_alternative(ty).is_some()
                    && arc_ops::holds_references(module, ty)
                    && !function.is_parameter(*symbol)
                {
                    // Tag 0 holds no value, so the first Store releases nothing.
                    let layout = crate::general_alternative::layout();
                    text.emit(I::store(layout, O::zero_initializer(), slot.clone()));
                }
                if is_region_type(ty) && !function.is_parameter(*symbol) {
                    // The first Store releases the "previous" region; a zeroed
                    // slot makes that a no-op instead of a garbage pointer.
                    text.emit(I::store(vector_ty(), O::zero_initializer(), slot.clone()));
                }
            }
            // Whether each binding a RELEASE ends is live, by symbol (a
            // parameter only released has no value slot).
            let mut released = analysis.released_symbols.iter().collect::<Vec<_>>();
            released.sort_by_key(|symbol| symbol.0);
            for symbol in released {
                let initial = function.is_parameter(*symbol) && !is_start;
                emit_flag_slot(text, &live_flag_name(*symbol), T::I1, O::bool(initial));
            }
            // Each call site receives a STRUCT result into storage of its own
            // (`return_storage`): zeroed, and owned only once a call wrote it.
            for (value, owner, ty) in super::return_storage::struct_result_destinations(analysis) {
                let layout = super::return_storage::struct_result_layout(module, ty, &owner);
                let slot = super::return_storage::struct_result_slot(value);
                text.assign(&slot, I::alloca(layout));
                let storage = super::return_storage::struct_storage_type(module, &owner);
                let slot = O::reg(slot);
                vectors::emit_zero(text, &storage, slot.clone());
                if crate::alternative_vectors::has_member(ty) {
                    let buffer =
                        super::return_storage::result_vector_buffer(text, module, ty, &owner, slot);
                    crate::alternative_vectors::initialize(
                        text,
                        module,
                        ty,
                        &buffer,
                        Some(&mut state),
                    );
                }
                emit_flag_slot(
                    text,
                    &super::return_storage::struct_result_owned(value),
                    T::Ptr,
                    O::null(),
                );
            }
            let mut dynamic_vector_buffers = analysis
                .dynamic_vector_buffers
                .iter()
                .copied()
                .collect::<Vec<_>>();
            dynamic_vector_buffers.sort_by_key(|value| value.0);
            for value in dynamic_vector_buffers {
                emit_flag_slot(text, &format!("dynvecowned{}", value.0), T::Ptr, O::null());
                let held = analysis.values.get(&value);
                if held.is_some_and(|ty| crate::dynamic_shapes::rank(ty) > 1) {
                    let rows = crate::emission1_dynamic::rows_slot(value.0);
                    emit_flag_slot(text, &rows, T::Ptr, O::null());
                }
                if let Some(Type::Vector { element, .. }) = held
                    && struct_owner(module, element).is_some()
                {
                    emit_flag_slot(text, &format!("dynveclen{}", value.0), T::I64, O::int(0));
                }
            }
            let mut multi_defs = analysis.multi_defs.iter().collect::<Vec<_>>();
            multi_defs.sort_by_key(|value| value.0);
            for value in multi_defs {
                text.assign(format!("sc{}", value.0), I::alloca(T::I1));
            }
            if let Some(frame) = frame {
                frame.emit_slots(text, analysis);
            }
            if !is_start {
                store_parameters(text, module, function, &symbol_names);
            }
        }
        let mut block_state = BlockState {
            constants: HashMap::new(),
            bindings: HashMap::new(),
        };
        for instruction in &block.instructions {
            state.span = instruction.span();
            if debug {
                mark_location(text, state.span, function.span);
            }
            if let Some(frame) = frame {
                frame.before(text, function, analysis, instruction);
            }
            lower_scalar_instruction(
                text,
                module,
                function,
                block.id,
                instruction,
                analysis,
                &symbol_names,
                &mut block_state,
                &mut state,
            )?;
            if let Some(frame) = frame {
                frame.after(text, function, analysis, instruction);
            }
        }
        state.control_flow.finish_block(block.id);
        lower_terminator(
            text,
            module,
            function,
            block.id,
            &block.terminator,
            analysis,
            &symbol_names,
            &mut block_state,
            &mut state,
        );
    }
    if debug {
        mark_location(text, function.span, function.span);
    }
    emit_traps(text, module, analysis, &symbol_names, &mut state);
    if let Some(frame) = frame.filter(|_| state.leaves_run) {
        frame.emit_leave(text, module, analysis, &symbol_names, &mut state);
    }
    text.end_function();
    state.control_flow.resolve(text)
}

fn reachable_block_ids(function: &Function) -> HashSet<u32> {
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.id.0, block))
        .collect::<HashMap<_, _>>();
    let mut reachable = HashSet::new();
    let mut pending = vec![function.entry.0];
    while let Some(id) = pending.pop() {
        if !reachable.insert(id) {
            continue;
        }
        let Some(block) = blocks.get(&id) else {
            continue;
        };
        match &block.terminator {
            Terminator::Jump { target } => pending.push(target.0),
            Terminator::Branch {
                then_block,
                else_block,
                ..
            } => {
                pending.push(then_block.0);
                pending.push(else_block.0);
            }
            Terminator::Return { .. } | Terminator::Stop { .. } => {}
        }
    }
    reachable
}

fn emit_traps(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    state: &mut EmissionState,
) {
    let exits = [
        (state.needs_numeric_overflow_trap, "trap_numeric_overflow"),
        (state.needs_bn_rt_trap, "trap_bn_rt"),
    ];
    for (needed, label) in exits {
        if !needed {
            continue;
        }
        text.label(label);
        if state.is_start {
            cleanup_owned_memory(text, module, analysis, symbols, state);
            text.emit(I::Ret {
                val: Some((T::I32, O::int(1))),
            });
        } else {
            if state.contains_runs {
                super::run_exits::emit_choice(text, label, state);
            }
            text.emit(I::call(T::Void, "exit", vec![(T::I32, O::int(1))]));
            text.emit(I::Unreachable);
        }
    }
}

/// `%{name} = alloca ty` holding `initial`.
fn emit_flag_slot(text: &mut crate::ir::LlvmModule, name: &str, ty: T, initial: O) {
    text.assign(name, I::alloca(ty.clone()));
    text.emit(I::store(ty, initial, O::reg(name)));
}

/// The first value id above every id `function` defines (an instruction's
/// destination, the previous content a write yields) and every id the
/// analysis typed: a value the lowering introduces starts here, so it never
/// names a real value, whether or not the analysis recorded that value.
fn first_unused_value(function: &Function, typed: impl Iterator<Item = ValueId>) -> u32 {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| {
            instruction_destination(instruction)
                .into_iter()
                .chain(bn_ir::instruction_result(instruction).map(|(value, _)| value))
        })
        .chain(typed)
        .map(|value| value.0)
        .max()
        .map_or(0, |highest| highest + 1)
}

#[cfg(test)]
#[path = "functions_tests.rs"]
mod tests;
