#![allow(clippy::wildcard_imports, clippy::match_same_arms)]
use super::*;
use crate::ir::LlvmType;

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(crate) fn validate_instruction(
    module: &Module,
    function: &Function,
    instruction: &Instruction,
    values: &HashMap<ValueId, Type>,
    symbols: &HashMap<SymbolId, Type>,
    functions: &HashMap<ValueId, &str>,
    strings: &[(ValueId, String)],
    module_functions: &std::collections::HashSet<&str>,
    intrinsics: &mut BTreeSet<crate::ir::Intrinsic>,
) -> Result<(), LoweringError> {
    let supported = match instruction {
        // Explicit ownership (proposal arc-shared-core-0.6.5) is lowered only
        // once the native backend executes it.
        // Explicit ownership (proposal arc-shared-core-0.6.5).
        Instruction::Retain {
            destination, ty, ..
        }
        | Instruction::Take {
            destination, ty, ..
        }
        | Instruction::TakeMember {
            destination, ty, ..
        } => llvm_type(values.get(destination).unwrap_or(ty)).is_some(),
        Instruction::EndBinding { .. } | Instruction::RunAs { .. } => true,
        Instruction::Constant { value, ty, .. } => match value {
            Constant::Integer(value) => llvm_type(ty).is_some() && parse_integer(value).is_some(),
            Constant::Float(value) => {
                llvm_type(ty).is_some() && parse_float_constant(value).is_some()
            }
            Constant::Boolean(_) | Constant::String(_) => llvm_type(ty).is_some(),
            Constant::Function(_)
            | Constant::Type(_)
            | Constant::HostArgs
            | Constant::HostConsole => true,
            Constant::NotAvailable => llvm_type(ty).is_some(),
            Constant::Null => true,
            Constant::EndOfFile => llvm_type(ty).is_some(),
        },
        Instruction::Phi { ty, .. } => llvm_type(ty).is_some(),
        Instruction::Default {
            ty,
            dimensions,
            dynamic_dimensions,
            ..
        } => {
            (dimensions.is_empty() && dynamic_dimensions.is_empty() && llvm_type(ty).is_some())
                || vectors::nested_default(ty, dimensions, dynamic_dimensions)
                || (matches!(ty, Type::Vector { element, dimensions: ty_dimensions, .. }
                if ty_dimensions.len() == 1
                    && dimensions.len() == 1
                    && dynamic_dimensions.is_empty()
                    && llvm_vector_dimension_supported(dimensions[0])
                    && llvm_type(ty).is_some()
                    && llvm_type(element).is_some_and(|element_llvm| matches!(
                    element_llvm,
                    LlvmType::I1 | LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64 | LlvmType::Float | LlvmType::Double | LlvmType::Ptr
                ) || crate::layout::is_one_of(&element_llvm, &[crate::layout::handle_result_ty(), crate::layout::status_pointer_ty(), crate::layout::status_endpoint_ty()])
                    || (is_net_endpoint_type(element) && element_llvm == crate::layout::vector_ty()))))
                || (matches!(ty, Type::Vector { element, dimensions: ty_dimensions, .. }
                if vectors::is_dynamic_vector(ty)
                    && dimensions.len() + dynamic_dimensions.len() == ty_dimensions.len()
                    && struct_copy_supported(module, element)
                    && llvm_type(ty).is_some()
                    && llvm_type(element).is_some_and(|element_llvm| matches!(
                    element_llvm,
                    LlvmType::I1 | LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64 | LlvmType::Float | LlvmType::Double | LlvmType::Ptr
                ) || crate::layout::is_one_of(&element_llvm, &[crate::layout::handle_result_ty(), crate::layout::status_pointer_ty(), crate::layout::status_endpoint_ty()])
                    || (is_net_endpoint_type(element) && element_llvm == crate::layout::vector_ty()))))
        }
        Instruction::Load {
            destination,
            symbol,
            ..
        } => {
            values.get(destination).and_then(llvm_type).is_some()
                && symbols.get(symbol).and_then(llvm_type).is_some()
        }
        Instruction::Store { value, symbol, .. } => {
            values.get(value).and_then(llvm_type).is_some()
                && symbols.get(symbol).and_then(llvm_type).is_some()
                && symbols
                    .get(symbol)
                    .is_none_or(|ty| struct_copy_supported(module, ty))
        }
        Instruction::Copy { source, ty, .. } if vectors::is_dynamic_vector(ty) => {
            values.get(source).and_then(llvm_type).is_some() && dynamic_copy_supported(module, ty)
        }
        Instruction::Copy { source, ty, .. } if crate::dynamic_buffers::has_member(ty) => {
            values.get(source).and_then(llvm_type).is_some()
                && crate::general_alternative::general_alternative(ty).is_some()
                && crate::dynamic_buffers::members(ty)
                    .all(|member| dynamic_copy_supported(module, member))
        }
        Instruction::Copy { source, ty, .. } => {
            values.get(source).and_then(llvm_type).is_some() && llvm_type(ty).is_some()
        }
        Instruction::Unary {
            operator,
            operand,
            ty,
            ..
        } => unary_supported(operator.as_str(), values.get(operand), ty),
        Instruction::Binary {
            destination,
            operator,
            left,
            right,
            ty,
            ..
        } => {
            let Some(left_ty) = values.get(left) else {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    "unknown value type",
                ));
            };
            let Some(right_ty) = values.get(right) else {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    "unknown value type",
                ));
            };
            let operator_name = operator.as_str();
            if let Some(intrinsic) = checked_intrinsic(left_ty, operator_name) {
                intrinsics.insert(intrinsic);
            }
            if *operator == bn_ir::BinaryOp::Power
                && let Some(intrinsic) = pow_intrinsic(ty)
            {
                intrinsics.insert(intrinsic);
            }
            if *operator == bn_ir::BinaryOp::Is {
                // The emitter decides which `IS` forms it lowers; asking it
                // on a scratch buffer keeps one rule and makes an unlowered
                // form a support diagnostic here (W4), not at emission.
                if matches!(ty, Type::Boolean)
                    && !emit_is(
                        &mut crate::ir::LlvmModule::new(),
                        *destination,
                        *left,
                        left_ty,
                        right_ty,
                    )
                {
                    let detail = bn_catalog::fill(
                        "llvm",
                        "is.unsupported",
                        &[
                            ("test", &crate::display_type(right_ty)),
                            ("value", &crate::display_type(left_ty)),
                        ],
                    );
                    return Err(unsupported_instruction(
                        module,
                        function,
                        instruction,
                        &detail,
                    ));
                }
                matches!(ty, Type::Boolean)
            } else {
                binary_supported(module, operator_name, left_ty, right_ty, ty)
            }
        }
        Instruction::Cast { value, ty, .. } => {
            cast_supported(values.get(value), ty)
                || values.get(value).is_some_and(|source| {
                    llvm_type(source) == Some(crate::layout::optional_float_ty())
                        && matches!(ty, Type::Float(_) | Type::FloatLiteral)
                })
        }
        Instruction::Call {
            callee, arguments, ..
        } => call_instruction_supported(
            module,
            function,
            instruction,
            callee,
            arguments,
            values,
            functions,
            strings,
            module_functions,
        )?,
        Instruction::Input { .. } => true,
        Instruction::Length { vector, .. } => {
            matches!(
                values.get(vector),
                Some(Type::HostArgs | Type::String | Type::Vector { .. } | Type::Pointer { .. })
            )
        }
        Instruction::Index {
            object, index, ty, ..
        } => {
            (matches!(values.get(object), Some(Type::HostArgs | Type::String))
                || values.get(object).is_some_and(is_native_vector)
                || values.get(object).is_some_and(is_native_pointer)
                || values.get(object).is_some_and(is_region_alternative)
                || values
                    .get(object)
                    .is_some_and(|held| crate::layout::general_region_member(held, ty).is_some()))
                && values.get(index).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::Vector {
            values: elements,
            ty,
            ..
        } => {
            llvm_type(ty).is_some()
                && matches!(
                    ty,
                    Type::Vector { dimensions, .. }
                        if dimensions.first().is_some_and(|length| {
                            length.fixed().is_some_and(|length| u32::try_from(length).is_ok())
                        })
                )
                && elements
                    .iter()
                    .all(|element| values.get(element).and_then(llvm_type).is_some())
                && match ty {
                    Type::Vector { element, .. } => struct_copy_supported(module, element),
                    _ => true,
                }
        }
        Instruction::Print {
            values: printed, ..
        } => printed
            .iter()
            .all(|value| values.get(value).is_some_and(printable_type)),
        Instruction::Allocate { ty, arguments, .. } => {
            llvm_type(ty).is_some()
                && (matches!(ty, Type::Pointer { .. })
                    && arguments
                        .iter()
                        .all(|argument| values.get(argument).and_then(llvm_type).is_some())
                    || !matches!(ty, Type::Pointer { .. }))
        }
        Instruction::Release { value, .. } => {
            // A STRING or HOST.Args index is a fresh buffer. Releasing it
            // ends that buffer. An index into a vector or pointer is a view.
            let indexed_view = function
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(|instruction| {
                    matches!(
                        instruction,
                        Instruction::Index { destination, object, .. }
                            if destination == value
                                && !matches!(
                                    values.get(object),
                                    Some(Type::String | Type::HostArgs)
                                )
                    )
                });
            if indexed_view {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    "RELEASE of an indexed element is unsupported",
                ));
            }
            values
                .get(value)
                .is_some_and(|ty| arc_ops::holds_references(module, ty) || llvm_type(ty).is_some())
        }
        Instruction::SetIndex {
            symbol,
            indices,
            value,
            ty,
            ..
        } => {
            symbols
                .get(symbol)
                .is_some_and(|container| match container {
                    Type::Vector { .. } => vector_store_supported(container, indices.len(), ty),
                    _ if !crate::layout::general_vector_members(container, indices.len(), ty)
                        .is_empty() =>
                    {
                        true
                    }
                    _ => {
                        indices.len() == 1
                            && (is_native_pointer(container)
                                || is_region_alternative(container)
                                || crate::layout::general_region_member(container, ty).is_some())
                    }
                })
                && indices
                    .iter()
                    .all(|index| values.get(index).and_then(llvm_type).is_some())
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::SetFieldIndex {
            symbol,
            target,
            indices,
            value,
            ty,
            ..
        } => {
            let bn_ir::FieldPath { path, fields, .. } = &**target;
            let field_ty = fields
                .as_ref()
                .and_then(|refs| refs.last())
                .zip(path.last())
                .and_then(|(field, name)| field_type(module, &field.owner, name));
            let receiver_supported = symbols.get(symbol).and_then(llvm_type) == Some(LlvmType::Ptr)
                || function.is_first_parameter(*symbol);
            let region_store = indices.len() == 1
                && field_ty
                    .as_ref()
                    .is_some_and(|field| is_native_pointer(field) || is_region_alternative(field));
            receiver_supported
                && (region_store
                    || field_ty.as_ref().is_some_and(|field| {
                        is_native_vector(field) && vector_store_supported(field, indices.len(), ty)
                    }))
                && indices
                    .iter()
                    .all(|index| values.get(index).and_then(llvm_type).is_some())
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::SetMemberIndex {
            object,
            member,
            indices,
            value,
            ty,
            ..
        } => {
            let field_ty = field_type(module, &member.owner, &member.name);
            store_supported(field_ty.as_ref(), indices.len(), ty)
                && values.get(object).and_then(llvm_type) == Some(LlvmType::Ptr)
                && indices
                    .iter()
                    .all(|index| values.get(index).and_then(llvm_type).is_some())
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::SetStaticIndex {
            target,
            indices,
            value,
            ty,
            ..
        } => {
            (indices.len() == 1 || store_supported(static_type(module, target), indices.len(), ty))
                && indices
                    .iter()
                    .all(|index| values.get(index).and_then(llvm_type).is_some())
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::CheckDimensions {
            vector, dimensions, ..
        } => {
            values.get(vector).and_then(llvm_type).is_some()
                && dimensions
                    .iter()
                    .all(|dimension| values.get(dimension).and_then(llvm_type).is_some())
        }
        Instruction::EnsureClass { .. } | Instruction::HoldMember { .. } => true,
        Instruction::Member {
            object, member, ty, ..
        } => {
            let bn_ir::MemberRef { name, owner, .. } = &**member;
            (owner == "Error"
                && matches!(name.as_str(), "Message" | "Operation" | "Cause" | "Domain")
                && values.get(object).and_then(llvm_type).is_some_and(|ty| {
                    crate::layout::is_one_of(
                        &ty,
                        &[
                            crate::layout::status_pointer_ty(),
                            crate::layout::status_endpoint_ty(),
                            crate::layout::handle_result_ty(),
                        ],
                    )
                }))
                || (owner == "Error"
                    && name == "Code"
                    && values.get(object).and_then(llvm_type).is_some_and(|ty| {
                        crate::layout::is_one_of(
                            &ty,
                            &[
                                crate::layout::status_pointer_ty(),
                                crate::layout::status_endpoint_ty(),
                                crate::layout::handle_result_ty(),
                            ],
                        )
                    }))
                || (owner == "HOST.Exec.Result"
                    && matches!(name.as_str(), "ReturnCode" | "Stdout" | "Stderr")
                    && values.get(object).and_then(llvm_type)
                        == Some(crate::layout::handle_result_ty())
                    && llvm_type(ty).is_some())
                || (member.field.is_some()
                    && values.get(object).and_then(llvm_type) == Some(LlvmType::Ptr)
                    && llvm_type(ty).is_some())
        }
        Instruction::SetMember {
            object, value, ty, ..
        } => {
            values.get(object).and_then(llvm_type) == Some(LlvmType::Ptr)
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::SetField {
            symbol,
            target,
            value,
            ty,
            ..
        } => {
            let bn_ir::FieldPath { path, .. } = &**target;
            !path.is_empty()
                && symbols.get(symbol).and_then(llvm_type) == Some(LlvmType::Ptr)
                && values.get(value).and_then(llvm_type).is_some()
                && llvm_type(ty).is_some()
        }
        Instruction::LoadStatic { ty, .. } => llvm_type(ty).is_some(),
        Instruction::StoreStatic { value, ty, .. } => {
            llvm_type(ty).is_some() && values.get(value).and_then(llvm_type).is_some()
        }
        Instruction::DispatchSubmit {
            queue,
            task,
            arguments,
            ty,
            ..
        } => {
            let signature = values.get(task).and_then(|ty| match ty {
                Type::Function { parameters, .. } => Some(parameters),
                _ => None,
            });
            llvm_type(ty) == Some(crate::layout::handle_result_ty())
                && queue.is_none_or(|queue| {
                    values.get(&queue).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                        && values.get(&queue).is_some_and(|ty| {
                            crate::dispatch_emission::library_task_symbols(module, ty).is_some()
                        })
                })
                && signature.is_some_and(|parameters| {
                    parameters.len() == arguments.len()
                        && arguments
                            .iter()
                            .zip(parameters)
                            .all(|(argument, parameter)| {
                                values
                                    .get(argument)
                                    .is_some_and(|argument| match parameter {
                                        Type::Integer(_) => matches!(
                                            argument,
                                            Type::Integer(_) | Type::IntegerLiteral(_)
                                        ),
                                        Type::Float(_) => {
                                            matches!(argument, Type::Float(_) | Type::FloatLiteral)
                                        }
                                        Type::Boolean => matches!(argument, Type::Boolean),
                                        Type::String => matches!(argument, Type::String),
                                        Type::Named(name) | Type::TypeName(name)
                                            if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP") =>
                                        {
                                            matches!(argument, Type::Named(a) | Type::TypeName(a) if a == name)
                                        }
                                        Type::ImportedNamed { name, .. }
                                        | Type::ImportedTypeName { name, .. }
                                            if dispatch_handle_name(name) =>
                                        {
                                            match argument {
                                                Type::ImportedNamed { name: aname, .. }
                                                | Type::ImportedTypeName { name: aname, .. } => {
                                                    aname == name
                                                }
                                                Type::Named(aname) | Type::TypeName(aname) => {
                                                    aname == name
                                                        || aname.ends_with(&format!(".{name}"))
                                                }
                                                _ => false,
                                            }
                                        }
                                        Type::Named(name) | Type::TypeName(name)
                                            if dispatch_handle_name(name)
                                                || dispatch_handle_name(
                                                    name.rsplit('.').next().unwrap_or(name),
                                                ) =>
                                        {
                                            let base = name.rsplit('.').next().unwrap_or(name);
                                            match argument {
                                                Type::ImportedNamed { name: aname, .. }
                                                | Type::ImportedTypeName { name: aname, .. } => {
                                                    aname == base
                                                }
                                                Type::Named(aname) | Type::TypeName(aname) => {
                                                    aname == base
                                                        || aname.ends_with(&format!(".{base}"))
                                                }
                                                _ => false,
                                            }
                                        }
                                        _ => false,
                                    })
                            })
                })
                && functions.contains_key(task)
        }
        Instruction::DispatchAwait {
            ticket,
            timeout,
            ty,
            ..
        } => {
            values.get(ticket).and_then(llvm_type) == Some(crate::layout::handle_result_ty())
                && values.get(ticket).is_some_and(|ty| {
                    crate::dispatch_emission::is_core_task(ty)
                        || crate::dispatch_emission::library_task_symbols(module, ty).is_some()
                })
                && values
                    .get(timeout)
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
                && (matches!(ty, Type::Unknown)
                    || is_void_type(ty)
                    || matches!(ty, Type::Alternative(alternatives) if void_or_error(alternatives)
                        || integer_or_error(alternatives)
                        || float_or_error(alternatives)
                        || string_or_error(alternatives)
                        || boolean_or_error(alternatives)))
        }
        Instruction::SizeOf { value, .. } => values.get(value) == Some(&Type::String),
        Instruction::ClearScreen { .. } | Instruction::Beep { .. } => false,
    };
    if supported {
        Ok(())
    } else {
        Err(unsupported_instruction(
            module,
            function,
            instruction,
            &unsupported_instruction_detail(instruction),
        ))
    }
}

pub(crate) fn printable_type(ty: &Type) -> bool {
    match ty {
        Type::Vector {
            element,
            dimensions,
        } => !dimensions.is_empty() && llvm_type(ty).is_some() && printable_type(element),
        Type::Alternative(members) => {
            llvm_type(ty).is_some()
                && (general_alternative(ty).is_none() || members.iter().all(printable_type))
        }
        Type::Boolean
        | Type::String
        | Type::Integer(_)
        | Type::IntegerLiteral(_)
        | Type::Float(_)
        | Type::FloatLiteral
        | Type::Named(_)
        | Type::ImportedNamed { .. }
        | Type::NotAvailable
        | Type::EndOfFile
        | Type::Null
        | Type::Pointer { .. } => llvm_type(ty).is_some(),
        _ => false,
    }
}

pub(crate) fn unary_supported(operator: &str, operand: Option<&Type>, ty: &Type) -> bool {
    let Some(operand) = operand else {
        return false;
    };
    matches!(
        (operator, llvm_type(operand), llvm_type(ty)),
        (
            "Plus" | "Minus" | "NOT",
            Some(LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64),
            Some(LlvmType::I8 | LlvmType::I16 | LlvmType::I32 | LlvmType::I64)
        ) | (
            "Plus" | "Minus",
            Some(LlvmType::Float),
            Some(LlvmType::Float)
        ) | (
            "Plus" | "Minus",
            Some(LlvmType::Double),
            Some(LlvmType::Double)
        ) | ("NOT", Some(LlvmType::I1), Some(LlvmType::I1))
    )
}

pub(crate) fn binary_supported(
    module: &Module,
    operator: &str,
    left: &Type,
    right: &Type,
    result: &Type,
) -> bool {
    let Some(left_llvm) = llvm_type(left) else {
        return false;
    };
    let Some(right_llvm) = llvm_type(right) else {
        return false;
    };
    let Some(result_llvm) = llvm_type(result) else {
        return false;
    };
    match operator {
        "MemberEqual" | "MemberNotEqual" => {
            result_llvm == LlvmType::I1
                && (crate::alternative_equality::compares_identity(module, left, right)
                    || crate::alternative_equality::has_member_equality(left, right))
        }
        "Assign" | "NotEqual" if crate::binary::compared_vector(left, right).is_some() => {
            result_llvm == LlvmType::I1
                && [left, right].into_iter().all(|ty| {
                    matches!(ty, Type::Vector { .. })
                        || crate::general_alternative::general_alternative(ty).is_some()
                })
        }
        "Equal" | "Assign" | "NotEqual"
            if matches!(left_llvm, LlvmType::Struct(_))
                && ![
                    crate::layout::vector_ty(),
                    crate::layout::handle_result_ty(),
                ]
                .contains(&left_llvm) =>
        {
            false
        }
        "Plus" | "Minus" | "Star" | "Multiply" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || left_llvm.is_floating() && right_llvm.is_floating() && result_llvm.is_floating()
                || integer_union_payload(left).is_some()
                    && integer_union_payload(right).is_some()
                    && result_llvm.is_integer()
                || (integer_union_payload(left).is_some() && right_llvm.is_integer()
                    || integer_union_payload(right).is_some() && left_llvm.is_integer())
                    && result_llvm.is_integer()
                || (float_union_payload(left).is_some() && right_llvm.is_floating()
                    || float_union_payload(right).is_some() && left_llvm.is_floating())
                    && result_llvm.is_floating()
                || float_union_payload(left).is_some()
                    && float_union_payload(right).is_some()
                    && result_llvm.is_floating()
                || operator == "Plus"
                    && left_llvm == LlvmType::Ptr
                    && right_llvm == LlvmType::Ptr
                    && result_llvm == LlvmType::Ptr
        }
        "Slash" | "Divide" => {
            left_llvm.is_floating() && right_llvm.is_floating() && result_llvm.is_floating()
                || left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_floating()
                || integer_union_payload(left).is_some()
                    && integer_union_payload(right).is_some()
                    && result_llvm.is_floating()
                || (integer_union_payload(left).is_some() && right_llvm.is_integer()
                    || integer_union_payload(right).is_some() && left_llvm.is_integer())
                    && result_llvm.is_floating()
                || (float_union_payload(left).is_some() && right_llvm.is_floating()
                    || float_union_payload(right).is_some() && left_llvm.is_floating())
                    && result_llvm.is_floating()
                || float_union_payload(left).is_some()
                    && float_union_payload(right).is_some()
                    && result_llvm.is_floating()
        }
        // IntegerLiteral is i64; expression results may be narrower INTEGER/BYTE/….
        // Emission coerces operands to the result width.
        "DIV" | "Percent" | "SHL" | "SHR" | "Power" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || operator == "Power"
                    && left_llvm.is_floating()
                    && right_llvm.is_floating()
                    && result_llvm.is_floating()
                || operator == "Power"
                    && left_llvm.is_integer()
                    && right_llvm.is_integer()
                    && result_llvm.is_floating()
        }
        "AND" | "OR" | "XOR" => {
            left_llvm.is_integer() && right_llvm.is_integer() && result_llvm.is_integer()
                || left_llvm == LlvmType::I1
                    && right_llvm == LlvmType::I1
                    && result_llvm == LlvmType::I1
        }
        "Less" | "LessEqual" | "Greater" | "GreaterEqual" | "Equal" | "Assign" | "NotEqual" => {
            result_llvm == LlvmType::I1
                && (left_llvm == right_llvm
                    || left_llvm.is_integer() && right_llvm.is_integer()
                    || left_llvm.is_floating() && right_llvm.is_floating())
                || result_llvm == LlvmType::I1
                    && (integer_union_payload(left).is_some() && right_llvm.is_integer()
                        || integer_union_payload(right).is_some() && left_llvm.is_integer())
        }
        _ => false,
    }
}

/// Whether a dynamic vector of type `ty` has a native copy.
fn dynamic_copy_supported(module: &Module, ty: &Type) -> bool {
    let Type::Vector { element, .. } = ty else {
        return false;
    };
    llvm_type(ty).is_some() && struct_copy_supported(module, element)
}

/// Whether a store of `stored` through `count` indices into the vector
/// `container` has a native form: an element, or a part of fewer dimensions.
pub(crate) fn vector_store_supported(container: &Type, count: usize, stored: &Type) -> bool {
    let Type::Vector {
        element,
        dimensions,
    } = container
    else {
        return false;
    };
    if count == 0 {
        return false;
    }
    if count == dimensions.len() {
        return llvm_type(element).is_some();
    }
    count < dimensions.len()
        && stored
            == &Type::Vector {
                element: element.clone(),
                dimensions: dimensions[count..].to_vec(),
            }
}

/// As [`vector_store_supported`], where one index may also address a region.
fn store_supported(container: Option<&Type>, count: usize, stored: &Type) -> bool {
    match container {
        Some(vector @ Type::Vector { .. }) => vector_store_supported(vector, count, stored),
        _ => count == 1,
    }
}

/// The type of a `STATIC`, as its loads and stores write it.
pub(crate) fn static_type<'a>(module: &'a Module, target: &bn_ir::StaticRef) -> Option<&'a Type> {
    let instructions = module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions);
    instructions
        .filter_map(|instruction| match instruction {
            Instruction::LoadStatic { target, ty, .. }
            | Instruction::StoreStatic { target, ty, .. } => Some((target, ty)),
            _ => None,
        })
        .find(|(place, _)| place.class == target.class && place.field == target.field)
        .map(|(_, ty)| ty)
}

pub(crate) fn llvm_vector_dimension_supported(length: usize) -> bool {
    length <= usize::try_from(u32::MAX).unwrap_or(usize::MAX)
}
