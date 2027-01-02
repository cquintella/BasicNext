// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Per-function analysis before emission: the LLVM type of every value and
// slot, and which runtime declarations, intrinsics, and traps the function needs.
#![allow(clippy::wildcard_imports, clippy::match_same_arms)]
use super::*;

pub(crate) fn analyze_function<'a>(
    module: &'a Module,
    function: &'a Function,
    module_functions: &std::collections::HashSet<&str>,
) -> Result<LoweringAnalysis<'a>, LoweringError> {
    let mut values = HashMap::<ValueId, Type>::new();
    let mut symbols = HashMap::new();
    let mut functions = HashMap::new();
    let mut strings = Vec::new();
    let mut input_count = 0;
    let mut uses_string_concat = false;
    let mut uses_bn_rt = false;
    let mut uses_temporal = false;
    let mut uses_float_print = false;
    let mut uses_string_ops = false;
    let mut uses_temporal_print = false;
    let mut uses_heap = false;
    let mut uses_arc = !function.weak_symbols.is_empty();
    let mut intrinsics = BTreeSet::new();
    let mut def_counts = HashMap::<ValueId, usize>::new();
    let mut caller_struct_results = HashSet::new();
    let mut previous_struct_storage = HashSet::new();
    let mut previous_owned_field_payloads = HashSet::new();
    let mut dynamic_vector_buffers = HashSet::new();
    // Bindings a `RELEASE` ends: a later use is checked at run time.
    let released_symbols = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::EndBinding { symbol, .. } => Some(*symbol),
            _ => None,
        })
        .collect::<HashSet<_>>();

    // A parameter has the type of its declaration, whatever a test narrows it to.
    symbols.extend(
        (function.parameters.iter())
            .filter(|parameter| llvm_type(&parameter.ty).is_some())
            .map(|parameter| (parameter.symbol, parameter.ty.clone())),
    );

    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::SetField {
                ty,
                previous: Some(previous),
                ..
            }
            | Instruction::SetMember {
                ty,
                previous: Some(previous),
                ..
            } = instruction
                && crate::layout::has_heap_storage(module, ty)
            {
                previous_owned_field_payloads.insert(*previous);
            }
            if let Instruction::Store {
                ty,
                previous: Some(previous),
                ..
            } = instruction
                && crate::alternative_structs::member(module, ty).is_some()
            {
                previous_struct_storage.insert(*previous);
            }
            if let Some(destination) = instruction_destination(instruction) {
                *def_counts.entry(destination).or_insert(0) += 1;
            }
            // A write's `previous` content has the written type.
            // A type without its own native form (`POINTER TO VOID`) takes
            // the form of the value it holds, as a `Store` does.
            if instruction_destination(instruction).is_none()
                && let Some((previous, ty)) = bn_ir::instruction_result(instruction)
            {
                let slot = match instruction {
                    Instruction::Store { symbol, .. } => symbols.get(symbol),
                    _ => None,
                };
                values.insert(previous, representable(ty, slot));
            }
            if let Instruction::SetField { ty, previous, .. }
            | Instruction::SetMember { ty, previous, .. }
            | Instruction::SetIndex { ty, previous, .. }
            | Instruction::SetMemberIndex { ty, previous, .. }
            | Instruction::SetFieldIndex { ty, previous, .. }
            | Instruction::SetStaticIndex { ty, previous, .. }
            | Instruction::Store { ty, previous, .. } = instruction
                && struct_owner(module, ty).is_some()
            {
                if let Some(previous) = previous {
                    previous_struct_storage.insert(*previous);
                }
                intrinsics.insert(crate::runtime_abi::memmove());
            }
            // An assignment to a vector of computed dimensions copies the
            // elements, and what they were when the IR releases it.
            if let Instruction::Store { ty, previous, .. }
            | Instruction::SetIndex { ty, previous, .. } = instruction
                && let Some(previous) = previous
                && vectors::is_dynamic_vector(ty)
            {
                uses_heap = true;
                intrinsics.insert(crate::runtime_abi::memmove());
                if arc_ops::holds_references(module, ty) {
                    dynamic_vector_buffers.insert(*previous);
                }
            }
            match instruction {
                Instruction::Retain {
                    destination,
                    value,
                    ty,
                    ..
                } => {
                    let held = values.get(value).cloned();
                    values.insert(*destination, representable(ty, held.as_ref()));
                }
                Instruction::Take {
                    destination,
                    symbol,
                    ty,
                    ..
                } => {
                    // Read as a `Load` reads the binding (a native handle
                    // keeps its alternative form).
                    let taken = loaded_type(symbols.get(symbol), ty);
                    values.insert(*destination, representable(&taken, symbols.get(symbol)));
                }
                Instruction::TakeMember {
                    destination, ty, ..
                } => {
                    values.insert(*destination, ty.clone());
                }
                Instruction::Constant {
                    destination,
                    value,
                    ty,
                    ..
                } => match value {
                    Constant::Function(name) => {
                        // A call of a BN function checks the stack first.
                        let user = name.strip_prefix("@super:").unwrap_or(name);
                        if module
                            .functions
                            .iter()
                            .any(|function| function.name == user)
                            || crate::analysis_calls::interface_call_targets(module, name).is_some()
                        {
                            uses_bn_rt = true;
                            intrinsics.insert(crate::runtime_abi::stack_pointer());
                        }
                        if matches!(name.as_str(), "HOST.Random.Random" | "HOST.Random.Seed") {
                            uses_bn_rt = true;
                        }
                        if is_bn_rt_host_call(name) {
                            uses_bn_rt = true;
                        }
                        if matches!(
                            name.as_str(),
                            "ASC" | "CHAR" | "VAL" | bn_ir::names::REQUIRE_LIVE
                        ) {
                            uses_bn_rt = true;
                            uses_heap |= name == "CHAR";
                        }
                        if native_call::native_binding(module, name).is_some() {
                            uses_bn_rt = true;
                        }
                        if matches!(
                            name.as_str(),
                            "Date.Parse"
                                | "Time.Parse"
                                | "Timestamp.Parse"
                                | "Timestamp.Format"
                                | "TimeZone.Offset"
                                | "TimeZone.IsDST"
                                | "Timestamp.AtZone"
                                | "Timestamp.FromLocal"
                        ) {
                            uses_temporal = true;
                        }
                        functions.insert(*destination, name.as_str());
                        values.insert(*destination, ty.clone());
                    }
                    Constant::String(value) => {
                        values.insert(*destination, ty.clone());
                        strings.push((*destination, value.clone()));
                    }
                    Constant::Type(_) => {
                        values.insert(*destination, ty.clone());
                    }
                    _ => {
                        values.insert(*destination, ty.clone());
                    }
                },
                Instruction::Default {
                    destination,
                    ty,
                    dimensions,
                    dynamic_dimensions,
                    ..
                } if (dimensions.is_empty() && dynamic_dimensions.is_empty())
                    || matches!(ty, Type::Vector { .. })
                        && dimensions.len() == 1
                        && dynamic_dimensions.is_empty()
                    || (matches!(ty, Type::Vector { element, dimensions: ty_dimensions, .. }
                        if ty_dimensions.len() == 1
                            && dimensions.is_empty()
                            && dynamic_dimensions.len() == 1
                            && llvm_type(element).is_some()))
                    || vectors::nested_default(ty, dimensions, dynamic_dimensions)
                    || (vectors::is_dynamic_vector(ty) && !dynamic_dimensions.is_empty()) =>
                {
                    if !dynamic_dimensions.is_empty() {
                        uses_heap = true;
                        dynamic_vector_buffers.insert(*destination);
                    }
                    values.insert(*destination, ty.clone());
                }
                Instruction::Phi {
                    destination, ty, ..
                } => {
                    values.insert(*destination, ty.clone());
                }
                Instruction::Load {
                    destination,
                    symbol,
                    ty,
                    ..
                } => {
                    let load_ty = loaded_type(symbols.get(symbol), ty);
                    values.insert(*destination, load_ty.clone());
                    symbols.entry(*symbol).or_insert(load_ty);
                }
                Instruction::Store { symbol, ty, .. } => {
                    // The slot always has the declared type: no fallback to the
                    // stored value's type.
                    if llvm_type(ty).is_none() {
                        return Err(unsupported_instruction(
                            module,
                            function,
                            instruction,
                            "stores of this type",
                        ));
                    }
                    symbols.insert(*symbol, ty.clone());
                    if is_struct_type(module, ty) {
                        uses_heap = true;
                        // A STRUCT store copies into the binding's storage.
                        intrinsics.insert(crate::runtime_abi::memmove());
                    }
                }
                Instruction::Copy {
                    destination, ty, ..
                } if vectors::is_dynamic_vector(ty) || crate::dynamic_buffers::has_member(ty) => {
                    uses_heap = true;
                    intrinsics.insert(crate::runtime_abi::memmove());
                    dynamic_vector_buffers.insert(*destination);
                    values.insert(*destination, ty.clone());
                }
                Instruction::Copy {
                    destination, ty, ..
                }
                | Instruction::Unary {
                    destination, ty, ..
                }
                | Instruction::Cast {
                    destination, ty, ..
                } => {
                    uses_bn_rt |= is_text_cast(instruction);
                    values.insert(*destination, ty.clone());
                }
                Instruction::Index {
                    destination,
                    object,
                    ty,
                    ..
                } => {
                    if values.get(object) == Some(&Type::String) {
                        uses_string_ops = true;
                        uses_heap = true;
                    }
                    values.insert(*destination, ty.clone());
                }
                Instruction::Binary {
                    destination,
                    operator,
                    left,
                    right,
                    ty,
                    ..
                } => {
                    if *operator == bn_ir::BinaryOp::Plus && *ty == Type::String {
                        uses_string_concat = true;
                    }
                    if matches!(
                        operator,
                        bn_ir::BinaryOp::Assign
                            | bn_ir::BinaryOp::NotEqual
                            | bn_ir::BinaryOp::MemberEqual
                            | bn_ir::BinaryOp::MemberNotEqual
                    ) {
                        if [left, right].into_iter().any(|side| {
                            values
                                .get(side)
                                .is_some_and(|ty| type_contains_string(module, ty))
                        }) {
                            uses_string_ops = true;
                        }
                        if [left, right].into_iter().any(|side| {
                            values
                                .get(side)
                                .is_some_and(|ty| super::binary::needs_memcmp(module, ty))
                        }) {
                            intrinsics.insert(crate::runtime_abi::memcmp());
                        }
                    }
                    values.insert(*destination, ty.clone());
                }
                Instruction::Call {
                    destination,
                    callee,
                    ty,
                    ..
                } => {
                    // A STRUCT a BN body returns (a default, directly, through a
                    // class or interface, or from a FUNCTION value) is written into
                    // storage of this frame (`return_storage`): copied into its
                    // binding's storage, destroyed when the next one replaces it and
                    // at the return.
                    let named = functions.get(callee).copied();
                    if returns_struct_to_caller(module, named, values.get(callee), ty) {
                        caller_struct_results.insert(*destination);
                    }
                    if !matches!(ty, Type::Named(name) if name == "VOID") {
                        let value_ty = if functions.get(callee).is_some_and(|name| {
                            matches!(
                                *name,
                                bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT
                                    | bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT
                                    | bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT
                                    | bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT
                                    | bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE
                            )
                        }) && !matches!(ty, Type::Alternative(_))
                        {
                            Type::Alternative(vec![ty.clone(), Type::Named("Error".into())])
                        } else {
                            ty.clone()
                        };
                        values.insert(*destination, value_ty);
                    }
                }
                Instruction::Input { destination, .. } => {
                    input_count += 1;
                    values.insert(*destination, Type::String);
                }
                Instruction::Length {
                    destination,
                    vector,
                    ..
                } if values.get(vector) == Some(&Type::HostArgs)
                    || values.get(vector) == Some(&Type::String) =>
                {
                    if values.get(vector) == Some(&Type::String) {
                        uses_string_ops = true;
                    }
                    values.insert(*destination, Type::Integer(IntegerType::Int32));
                }
                Instruction::Vector {
                    destination, ty, ..
                } => {
                    if let Type::Vector { element, .. } = ty
                        && is_struct_type(module, element)
                    {
                        uses_heap = true;
                    }
                    values.insert(*destination, ty.clone());
                }
                Instruction::SizeOf { destination, .. } => {
                    values.insert(*destination, Type::Integer(IntegerType::Int32));
                }
                Instruction::DispatchSubmit {
                    destination, ty, ..
                }
                | Instruction::DispatchAwait {
                    destination, ty, ..
                } => {
                    uses_bn_rt = true;
                    values.insert(*destination, ty.clone());
                }
                Instruction::Print {
                    values: printed, ..
                } => {
                    fn type_contains(ty: &Type, pred: &impl Fn(&Type) -> bool) -> bool {
                        if pred(ty) {
                            return true;
                        }
                        match ty {
                            Type::Vector { element, .. } => type_contains(element, pred),
                            Type::Alternative(members) => {
                                members.iter().any(|member| type_contains(member, pred))
                            }
                            _ => false,
                        }
                    }
                    if printed
                        .iter()
                        .filter_map(|value| values.get(value))
                        .any(|ty| {
                            type_contains(ty, &|member| {
                                matches!(
                                    member,
                                    Type::Float(_)
                                        | Type::FloatLiteral
                                        | Type::NotAvailable
                                        | Type::Alternative(_)
                                )
                            })
                        })
                    {
                        uses_float_print = true;
                    }
                    if printed
                        .iter()
                        .filter_map(|value| values.get(value))
                        .any(|ty| {
                            type_contains(ty, &|member| {
                                matches!(member, Type::Named(name) if name == "DATE" || name == "TIME")
                            })
                        })
                    {
                        uses_temporal_print = true;
                    }
                }
                Instruction::Length {
                    destination,
                    vector,
                    ..
                } if matches!(
                    values.get(vector),
                    Some(Type::Vector { .. } | Type::Pointer { .. })
                ) =>
                {
                    values.insert(*destination, Type::Integer(IntegerType::Int32));
                }
                Instruction::Allocate {
                    destination, ty, ..
                } => {
                    uses_heap = true;
                    values.insert(*destination, ty.clone());
                }
                Instruction::Release { .. } => {
                    uses_heap = true;
                }
                Instruction::EnsureClass { .. }
                | Instruction::CheckDimensions { .. }
                | Instruction::HoldMember { .. }
                | Instruction::EndBinding { .. }
                | Instruction::RunAs { .. } => {}
                Instruction::SetIndex { symbol, ty, .. } => {
                    // `ty` is the element type: the binding holds the region.
                    symbols.entry(*symbol).or_insert_with(|| Type::Pointer {
                        element: Box::new(ty.clone()),
                        length: bn_types::PointerLength::Dynamic,
                    });
                }
                Instruction::SetMember { .. }
                | Instruction::SetMemberIndex { .. }
                | Instruction::SetField { .. }
                | Instruction::SetFieldIndex { .. }
                | Instruction::SetStaticIndex { .. } => {}
                Instruction::Member {
                    destination, ty, ..
                } => {
                    values.insert(*destination, ty.clone());
                }
                Instruction::LoadStatic {
                    destination, ty, ..
                } => {
                    values.insert(*destination, ty.clone());
                }
                Instruction::StoreStatic { ty, previous, .. } => {
                    if let Some(previous) = previous
                        && crate::alternative_structs::storage_owner(module, ty).is_some()
                    {
                        previous_struct_storage.insert(*previous);
                    }
                    if vectors::has_fixed_storage(ty) {
                        intrinsics.insert(crate::runtime_abi::memmove());
                    }
                    uses_bn_rt |= vectors::carries_nested_vector(ty);
                }
                Instruction::Length { .. }
                | Instruction::ClearScreen { .. }
                | Instruction::Beep { .. }
                | Instruction::Default { .. } => {}
            }
        }
    }

    for block in &function.blocks {
        for instruction in &block.instructions {
            validate_instruction(
                module,
                function,
                instruction,
                &values,
                &symbols,
                &functions,
                &strings,
                module_functions,
                &mut intrinsics,
            )?;
        }
    }
    // A general alternative with an object member: the member must be a
    // class, interface, or STRUCT with a native layout.
    let unsupported_object = |ty: &Type| {
        general_alternative(ty).is_some_and(|members| {
            members.iter().any(|member| {
                crate::layout::pointer_member(member)
                    && !arc_ops::is_object_type(module, member)
                    && struct_owner(module, member).is_none()
            })
        })
    };
    if let Some(instruction) = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find(|instruction| {
            instruction_destination(instruction)
                .and_then(|value| values.get(&value))
                .is_some_and(unsupported_object)
        })
    {
        return Err(unsupported_instruction(
            module,
            function,
            instruction,
            "an alternative with a STRUCT member",
        ));
    }

    let mut dynamic_vector_targets = std::collections::HashSet::new();
    let mut value_uses = HashMap::<ValueId, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            for used in bn_ir::instruction_uses(instruction) {
                *value_uses.entry(used).or_insert(0) += 1;
            }
            if let Instruction::Store {
                value,
                previous,
                ty,
                ..
            } = instruction
                && (previous.is_none() && vectors::is_dynamic_vector(ty)
                    || crate::dynamic_buffers::has_member(ty))
                && (!dynamic_vector_buffers.contains(value)
                    || !dynamic_vector_targets.insert(*value))
            {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    bn_catalog::text("llvm", "msg.dynamic_vector_copy_or_alias"),
                ));
            }
        }
        if let bn_ir::Terminator::Return {
            value: Some(returned),
        } = &block.terminator
        {
            *value_uses.entry(*returned).or_insert(0) += 1;
            if (vectors::is_dynamic_vector(&function.return_type)
                || values.get(returned).is_some_and(vectors::is_dynamic_vector))
                && let Some(instruction) = block.instructions.last()
            {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    bn_catalog::text("llvm", "msg.dynamic_vector_return"),
                ));
            }
        }
    }
    let mut consumable_string_concats = HashSet::new();
    for block in &function.blocks {
        for (idx, instruction) in block.instructions.iter().enumerate() {
            let Instruction::Binary {
                destination,
                operator,
                left,
                right,
                ty,
                ..
            } = instruction
            else {
                continue;
            };
            if *operator != bn_ir::BinaryOp::Plus || *ty != Type::String || left == right {
                continue;
            }
            let next_store_overwrites_loaded_symbol = idx > 0
                && matches!(
                    (&block.instructions[idx - 1], block.instructions.get(idx + 1)),
                    (
                        Instruction::Load {
                            destination: loaded,
                            symbol: load_sym,
                            ..
                        },
                        Some(Instruction::Store {
                            symbol: store_sym,
                            value: stored,
                            previous: Some(_),
                            ..
                        }),
                    ) if loaded == left
                        && load_sym == store_sym
                        && stored == destination
                        && value_uses.get(left) == Some(&1)
                        && value_uses.get(destination) == Some(&1)
                );
            let released_right_after = value_uses.get(left) == Some(&2)
                && matches!(
                    block.instructions.get(idx + 1),
                    Some(Instruction::Release { value: released, .. }) if released == left
                );
            if next_store_overwrites_loaded_symbol || released_right_after {
                consumable_string_concats.insert(*destination);
            }
        }
    }
    if symbols.values().any(vectors::has_fixed_storage)
        || vectors::has_fixed_storage(&function.return_type)
    {
        intrinsics.insert(crate::runtime_abi::memmove());
    }
    uses_string_ops |= values
        .values()
        .chain(symbols.values())
        .any(|ty| arc_ops::contains_string(module, ty));
    uses_bn_rt |= values
        .values()
        .chain(symbols.values())
        .any(|ty| vectors::is_dynamic_vector(ty) && crate::dynamic_shapes::rank(ty) > 1);
    uses_bn_rt |= symbols.values().any(vectors::carries_nested_vector)
        || vectors::carries_nested_vector(&function.return_type)
        || (function.blocks.iter().flat_map(|block| &block.instructions)).any(|instruction| {
            matches!(instruction, Instruction::Call { ty, .. } if vectors::carries_nested_vector(ty))
        });
    uses_arc |= values.values().chain(symbols.values()).any(|ty| {
        crate::type_names::boxed_library_handle_class(module, ty).is_some()
            || crate::type_names::is_interface_type(module, ty)
    }) || crate::type_names::boxed_library_handle_class(module, &function.return_type)
        .is_some()
        || crate::type_names::is_interface_type(module, &function.return_type);
    uses_arc |= function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| match instruction {
            Instruction::Retain { .. } | Instruction::TakeMember { .. } => true,
            Instruction::Release { value, .. } => values
                .get(value)
                .is_some_and(|ty| arc_ops::holds_references(module, ty)),
            Instruction::Allocate { ty, .. } => is_class_type(module, ty) || is_region_type(ty),
            Instruction::Member { member, .. } | Instruction::SetMember { member, .. } => member
                .field
                .as_ref()
                .is_some_and(|field| module.field_is_weak(field)),
            Instruction::LoadStatic { target, .. } | Instruction::StoreStatic { target, .. } => {
                module.static_is_weak(&target.class, &target.field)
            }
            _ => false,
        });
    let function_values = super::call_emission::function_values(function)
        .into_iter()
        .filter(|(_, name)| module.functions.iter().any(|known| known.name == *name))
        .map(|(value, _)| value)
        .collect();
    let multi_defs = def_counts
        .into_iter()
        .filter_map(|(value, count)| (count > 1).then_some(value))
        .collect();
    let constant_literals =
        crate::vector_literals::ConstantLiterals::of(function, &value_uses, &multi_defs);
    Ok(LoweringAnalysis {
        module,
        constant_literals,
        function_values,
        values,
        symbols,
        functions,
        strings,
        input_count,
        released_symbols,
        caller_struct_results,
        previous_struct_storage,
        previous_owned_field_payloads,
        dynamic_vector_buffers,
        consumable_string_concats,
        uses_string_concat,
        uses_bn_rt,
        uses_temporal,
        uses_float_print,
        uses_string_ops,
        uses_temporal_print,
        uses_heap: uses_heap || uses_arc,
        uses_arc,
        multi_defs,
        intrinsics,
    })
}

/// `ty`, or `fallback` when `ty` has no native form of its own (`POINTER TO
/// VOID` takes the form of the region it holds).
fn representable(ty: &Type, fallback: Option<&Type>) -> Type {
    if llvm_type(ty).is_some() {
        ty.clone()
    } else {
        fallback.cloned().unwrap_or_else(|| ty.clone())
    }
}

fn type_contains_string(module: &Module, ty: &Type) -> bool {
    match ty {
        Type::String => true,
        // Two of them compare by their message.
        _ if is_error_type(ty) => true,
        Type::Vector { element, .. } | Type::Pointer { element, .. } => {
            type_contains_string(module, element)
        }
        Type::Alternative(members) => members.iter().any(|m| type_contains_string(module, m)),
        _ => {
            if let Some(owner) = struct_owner(module, ty) {
                class_layout_fields(module, &owner)
                    .into_iter()
                    .any(|f| type_contains_string(module, &f.ty))
            } else {
                false
            }
        }
    }
}

/// Whether a call of `ty` writes a STRUCT a BN body returns into storage of
/// the calling frame: a named BN function or interface member (`named`), or
/// a FUNCTION value (`callee_ty`).
fn returns_struct_to_caller(
    module: &Module,
    named: Option<&str>,
    callee_ty: Option<&Type>,
    ty: &Type,
) -> bool {
    if crate::alternative_structs::storage_owner(module, ty).is_none() {
        return false;
    }
    match named {
        Some(name) => {
            module
                .functions
                .iter()
                .any(|function| function.name == name)
                || crate::analysis_calls::interface_call_targets(module, name).is_some()
        }
        None => matches!(callee_ty, Some(Type::Function { .. })),
    }
}

pub(crate) fn instruction_destination(instruction: &Instruction) -> Option<ValueId> {
    match instruction {
        Instruction::Constant { destination, .. }
        | Instruction::Default { destination, .. }
        | Instruction::Phi { destination, .. }
        | Instruction::Load { destination, .. }
        | Instruction::Retain { destination, .. }
        | Instruction::Take { destination, .. }
        | Instruction::TakeMember { destination, .. }
        | Instruction::Copy { destination, .. }
        | Instruction::Unary { destination, .. }
        | Instruction::Binary { destination, .. }
        | Instruction::Cast { destination, .. }
        | Instruction::Call { destination, .. }
        | Instruction::DispatchSubmit { destination, .. }
        | Instruction::DispatchAwait { destination, .. }
        | Instruction::Input { destination, .. }
        | Instruction::Vector { destination, .. }
        | Instruction::Index { destination, .. }
        | Instruction::Member { destination, .. }
        | Instruction::Length { destination, .. }
        | Instruction::SizeOf { destination, .. }
        | Instruction::Allocate { destination, .. }
        | Instruction::LoadStatic { destination, .. } => Some(*destination),
        Instruction::Store { .. }
        | Instruction::SetIndex { .. }
        | Instruction::SetMemberIndex { .. }
        | Instruction::SetFieldIndex { .. }
        | Instruction::SetStaticIndex { .. }
        | Instruction::SetMember { .. }
        | Instruction::SetField { .. }
        | Instruction::Print { .. }
        | Instruction::ClearScreen { .. }
        | Instruction::Beep { .. }
        | Instruction::Release { .. }
        | Instruction::EndBinding { .. }
        | Instruction::RunAs { .. }
        | Instruction::CheckDimensions { .. }
        | Instruction::HoldMember { .. }
        | Instruction::EnsureClass { .. }
        | Instruction::StoreStatic { .. } => None,
    }
}
