// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Block terminators and returns (including `T OR Error` return values),
// cleanup of owned memory at function exit, and `PRINT` of values.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::{CastOp, InstSink, LlvmInst, LlvmOperand, LlvmType};
use arc_runtime::{STOP_CODE_GLOBAL, STOPPING_GLOBAL};

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_terminator(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    block_id: BlockId,
    terminator: &Terminator,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    _block_state: &mut BlockState,
    state: &mut EmissionState,
) {
    match terminator {
        Terminator::Jump { target } => {
            text.emit(LlvmInst::Br {
                dest: format!("b{}", target.0),
            });
        }
        Terminator::Branch {
            condition,
            then_block,
            else_block,
        } => {
            let operand = i1_operand(text, analysis, state, *condition);
            text.emit(LlvmInst::CondBr {
                cond: operand,
                true_dest: format!("b{}", then_block.0),
                false_dest: format!("b{}", else_block.0),
            });
        }
        Terminator::Return { value: None } if state.is_start => {
            cleanup_owned_memory(text, module, analysis, symbols, state);
            if statics::has_counted_library_statics(module) {
                text.emit(statics::account_call());
            }
            text.emit(LlvmInst::Ret {
                val: Some((LlvmType::I32, LlvmOperand::int(0))),
            });
        }
        Terminator::Return { value: None } if state.return_llvm == LlvmType::Void => {
            cleanup_owned_memory(text, module, analysis, symbols, state);
            text.emit(LlvmInst::Ret { val: None });
        }
        Terminator::Return { value: None }
            if state.return_llvm == crate::layout::handle_result_ty() =>
        {
            cleanup_owned_memory(text, module, analysis, symbols, state);
            let union = union_ty();
            let tag = text.fresh_tag();
            let (r0, r1, r2) = (
                format!("implicitret0_{tag}"),
                format!("implicitret1_{tag}"),
                format!("implicitret2_{tag}"),
            );
            text.assign(
                &r0,
                LlvmInst::insert(
                    union.clone(),
                    LlvmOperand::undef(),
                    LlvmType::I1,
                    LlvmOperand::bool(false),
                    0,
                ),
            );
            text.assign(
                &r1,
                LlvmInst::insert(
                    union.clone(),
                    LlvmOperand::reg(&r0),
                    LlvmType::Ptr,
                    LlvmOperand::null(),
                    1,
                ),
            );
            text.assign(
                &r2,
                LlvmInst::insert(
                    union,
                    LlvmOperand::reg(&r1),
                    LlvmType::I64,
                    LlvmOperand::int(0),
                    2,
                ),
            );
            text.emit(LlvmInst::Ret {
                val: Some((union_ty(), LlvmOperand::reg(&r2))),
            });
        }
        Terminator::Return { value: None } => text.emit(LlvmInst::Unreachable),
        Terminator::Stop { code: value } if !state.is_start => {
            let stop_ty = analysis.values.get(value).expect("validated stop type");
            traps::emit_exit_range_check(text, module, block_id, *value, stop_ty, state);
            let operand = coerce_return_operand(text, *value, stop_ty);
            cleanup_owned_memory(text, module, analysis, symbols, state);
            // The caller sees the STOP through `$stopping` and releases its
            // own locals in turn (0.7.md, "`STOP`"); the value returned is
            // never read.
            text.emit(LlvmInst::store(
                LlvmType::I32,
                operand,
                LlvmOperand::global(STOP_CODE_GLOBAL),
            ));
            text.emit(LlvmInst::store(
                LlvmType::I1,
                LlvmOperand::bool(true),
                LlvmOperand::global(STOPPING_GLOBAL),
            ));
            text.emit(LlvmInst::Ret {
                val: (state.return_llvm != LlvmType::Void)
                    .then(|| (state.return_llvm.clone(), LlvmOperand::zero_initializer())),
            });
        }
        Terminator::Return { value: Some(value) } if !state.is_start => {
            if state.return_llvm == LlvmType::Void {
                cleanup_owned_memory(text, module, analysis, symbols, state);
                text.emit(LlvmInst::Ret { val: None });
            } else {
                let value_ty = analysis.values.get(value).expect("validated return type");
                let union_return = state.return_llvm == crate::layout::handle_result_ty();
                let operand = if state.return_llvm == crate::general_alternative::layout()
                    || union_return && matches!(value_ty, Type::NotAvailable | Type::EndOfFile)
                    // An `Error` returned as `Endpoint OR Error` / `Addresses OR
                    // Error`.
                    || (crate::layout::is_one_of(&state.return_llvm, &[crate::layout::status_endpoint_ty(), crate::layout::status_pointer_ty()])
                        && is_error_type(value_ty))
                {
                    coerce_to_type(text, module, *value, value_ty, &function.return_type)
                } else if union_return
                    && let Some(operand) = union_success_operand(text, module, *value, value_ty)
                {
                    operand
                } else if state.return_llvm.is_integer()
                    && llvm_type(value_ty)
                        .is_some_and(|ty| ty.is_integer() && ty != state.return_llvm)
                {
                    coerce_to_type(
                        text,
                        module,
                        *value,
                        value_ty,
                        match state.return_llvm {
                            LlvmType::I8 => &Type::Integer(IntegerType::Int8),
                            LlvmType::I16 => &Type::Integer(IntegerType::Int16),
                            LlvmType::I32 => &Type::Integer(IntegerType::Int32),
                            _ => &Type::Integer(IntegerType::Int64),
                        },
                    )
                } else {
                    LlvmOperand::reg(format!("v{}", value.0))
                };
                // A returned STRUCT or vector leaves the dying frame by one copy
                // into storage its caller passed (`return_storage`).
                let storage = LlvmOperand::reg(super::return_storage::RETURN_STORAGE_PARAM);
                let operand = match super::return_storage::storage_of(module, function) {
                    // A `Default` built its STRUCT in that storage already.
                    Some(super::return_storage::ReturnStorage::Struct(_))
                        if function.kind == FunctionKind::Default =>
                    {
                        storage
                    }
                    Some(super::return_storage::ReturnStorage::Struct(owner)) => {
                        // The function gives its references to the caller: the
                        // copy counts none.
                        let copy_witness = arc_runtime::struct_copy_storage_witness_name(&owner);
                        text.emit(LlvmInst::call(
                            LlvmType::Void,
                            &copy_witness,
                            vec![(LlvmType::Ptr, storage.clone()), (LlvmType::Ptr, operand)],
                        ));
                        storage
                    }
                    Some(super::return_storage::ReturnStorage::AlternativeStruct(owner)) => {
                        let ty = &function.return_type;
                        let operand = if crate::alternative_vectors::has_member(ty) {
                            let buffer = super::return_storage::result_vector_buffer(
                                text,
                                module,
                                ty,
                                &owner,
                                storage.clone(),
                            );
                            let out = format!("structret_altvec{}", text.fresh_tag());
                            crate::alternative_vectors::relocate(
                                text, module, ty, &operand, &buffer, &out,
                            );
                            LlvmOperand::reg(out)
                        } else {
                            operand
                        };
                        crate::alternative_structs::relocate(text, &owner, ty, operand, storage)
                    }
                    Some(super::return_storage::ReturnStorage::Vector) => {
                        let out = format!("vrout{}", text.fresh_tag());
                        vectors::emit_vector_relocate(
                            text,
                            module,
                            &operand,
                            &function.return_type,
                            &storage,
                            &out,
                        )
                        .map_or(operand, |()| LlvmOperand::reg(out))
                    }
                    None => operand,
                };
                cleanup_owned_memory(text, module, analysis, symbols, state);
                let layout = state.return_llvm.clone();
                text.emit(LlvmInst::Ret {
                    val: Some((layout, operand)),
                });
            }
        }
        Terminator::Return { value: Some(value) } | Terminator::Stop { code: value } => {
            let return_ty = analysis.values.get(value).expect("validated return type");
            if state.is_start && !matches!(return_ty, Type::Integer(_) | Type::IntegerLiteral(_)) {
                let union = crate::layout::handle_result_ty();
                let own = LlvmOperand::reg(format!("v{}", value.0));
                let tag = text.fresh_tag();
                let is_err = format!("starterriserr{tag}");
                text.assign(&is_err, LlvmInst::extract(union.clone(), own.clone(), 0));
                let err_block = format!("starterr{tag}");
                let ok_block = format!("startok{tag}");
                text.emit(LlvmInst::cond_br(
                    LlvmOperand::reg(&is_err),
                    &err_block,
                    &ok_block,
                ));
                state.control_flow.label(text, err_block);
                text.assign(
                    format!("starterrptr{tag}"),
                    LlvmInst::extract(union.clone(), own.clone(), 1),
                );
                text.assign(
                    format!("starterrcode{tag}"),
                    LlvmInst::extract(union, own, 2),
                );
                let args = vec![
                    (
                        LlvmType::I64,
                        LlvmOperand::reg(format!("starterrcode{tag}")),
                    ),
                    (LlvmType::Ptr, LlvmOperand::reg(format!("starterrptr{tag}"))),
                ];
                // `START_ERROR` at `Start`, as `bni` reports a returned `Error`.
                text.emit(LlvmInst::call(
                    LlvmType::Void,
                    crate::runtime_abi::ERROR_START.name,
                    args,
                ));
                let saved = state.span;
                if let Some(entry) = module.entry() {
                    state.span = entry.span;
                }
                let set = traps::trap_set_symbol(state, &[bn_diag::DiagId::START_ERROR]);
                state.span = saved;
                text.emit(crate::runtime_abi::TRAP_REPORT_FAILURE.call([LlvmOperand::global(set)]));
                arc_ops::emit_string_buffer(
                    text,
                    arc_ops::Ownership::Release,
                    &LlvmOperand::reg(format!("starterrptr{tag}")),
                );
                cleanup_owned_memory(text, module, analysis, symbols, state);
                if statics::has_counted_library_statics(module) {
                    text.emit(statics::account_call());
                }
                text.emit(LlvmInst::Ret {
                    val: Some((LlvmType::I32, LlvmOperand::int(1))),
                });
                state.control_flow.label(text, ok_block);
                cleanup_owned_memory(text, module, analysis, symbols, state);
                if statics::has_counted_library_statics(module) {
                    text.emit(statics::account_call());
                }
                text.emit(LlvmInst::Ret {
                    val: Some((LlvmType::I32, LlvmOperand::int(0))),
                });
            } else {
                traps::emit_exit_range_check(text, module, block_id, *value, return_ty, state);
                let operand = coerce_return_operand(text, *value, return_ty);
                cleanup_owned_memory(text, module, analysis, symbols, state);
                if state.is_start && statics::has_counted_library_statics(module) {
                    text.emit(statics::account_call());
                }
                text.emit(LlvmInst::Ret {
                    val: Some((LlvmType::I32, operand)),
                });
            }
        }
    }
}

pub(crate) fn union_ty() -> LlvmType {
    LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I64])
}

/// A success value as a `T OR Error` result (`{ i1 false, ptr, i64 }`): a
/// STRING in the pointer, an integer, float bits, `BOOLEAN` or pointer bits
/// in the payload. `None` when `ty` is none of those.
fn union_success_operand(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    ty: &Type,
) -> Option<crate::ir::LlvmOperand> {
    let v = value.0;
    let own = LlvmOperand::reg(format!("v{v}"));
    let (message, payload) = match ty {
        Type::Integer(_) | Type::IntegerLiteral(_) => (
            LlvmOperand::null(),
            coerce_to_type(text, module, value, ty, &Type::Integer(IntegerType::Int64)),
        ),
        Type::Float(_) | Type::FloatLiteral => {
            let wide = coerce_to_type(text, module, value, ty, &Type::Float(FloatType::Float64));
            let bits = LlvmInst::cast(CastOp::BitCast, LlvmType::Double, wide, LlvmType::I64);
            text.assign(format!("retunionbits{v}"), bits);
            (
                LlvmOperand::null(),
                LlvmOperand::reg(format!("retunionbits{v}")),
            )
        }
        Type::String => (own, LlvmOperand::int(0)),
        Type::Boolean => {
            text.assign(
                format!("retunionbool{v}"),
                LlvmInst::cast(CastOp::ZExt, LlvmType::I1, own, LlvmType::I64),
            );
            (
                LlvmOperand::null(),
                LlvmOperand::reg(format!("retunionbool{v}")),
            )
        }
        _ if llvm_type(ty) == Some(LlvmType::Ptr) => {
            if crate::type_names::boxed_library_handle_class(module, ty).is_some() {
                crate::arc_ops::library_ownership::emit_unbox_library_handle(
                    text,
                    own,
                    format!("retunionbits{v}"),
                );
                (
                    LlvmOperand::null(),
                    LlvmOperand::reg(format!("retunionbits{v}")),
                )
            } else if crate::type_names::is_integer_handle_type(module, ty) {
                text.assign(
                    format!("retunionbits{v}"),
                    LlvmInst::cast(CastOp::PtrToInt, LlvmType::Ptr, own, LlvmType::I64),
                );
                (
                    LlvmOperand::null(),
                    LlvmOperand::reg(format!("retunionbits{v}")),
                )
            } else if let Some(owner) = crate::alternative_structs::storage_owner(module, ty) {
                let copy = arc_ops::library_ownership::emit_boxed_struct_copy(
                    text,
                    module,
                    &owner,
                    &own,
                    &format!("structret{v}"),
                );
                (copy, LlvmOperand::int(0))
            } else {
                (own, LlvmOperand::int(0))
            }
        }
        _ => return None,
    };
    let union = union_ty();
    let tag = LlvmOperand::reg(format!("retuniontag{v}"));
    let with_message = LlvmOperand::reg(format!("retunionmessage{v}"));
    text.assign(
        format!("retuniontag{v}"),
        LlvmInst::insert(
            union.clone(),
            LlvmOperand::undef(),
            LlvmType::I1,
            LlvmOperand::bool(false),
            0,
        ),
    );
    text.assign(
        format!("retunionmessage{v}"),
        LlvmInst::insert(union.clone(), tag, LlvmType::Ptr, message, 1),
    );
    text.assign(
        format!("retunion{v}"),
        LlvmInst::insert(union, with_message, LlvmType::I64, payload, 2),
    );
    Some(LlvmOperand::reg(format!("retunion{v}")))
}

/// Frees what the function owns outside ARC (the IR releases objects):
/// `INPUT` lines, `STRUCT` copies, and log resources.
pub(crate) fn cleanup_owned_memory(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    state: &mut EmissionState,
) {
    let cleanup = state.input_cleanup_count;
    state.input_cleanup_count += 1;
    let reg = LlvmOperand::reg;
    let free = |text: &mut crate::ir::LlvmModule, pointer: String| {
        text.emit(LlvmInst::call(
            LlvmType::Void,
            "free",
            vec![(LlvmType::Ptr, reg(pointer))],
        ));
    };
    let mut struct_symbols = Vec::new();
    #[expect(
        clippy::iter_over_hash_type,
        reason = "collected, then sorted by symbol id below"
    )]
    for (symbol, ty) in &analysis.symbols {
        if let Some(owner) = crate::alternative_structs::storage_owner(module, ty) {
            struct_symbols.push((symbol.0, *symbol, owner));
        }
    }
    struct_symbols.sort_by_key(|(raw, _, _)| *raw);
    for (_, symbol, owner) in struct_symbols {
        let slot = symbols[&symbol];
        let destroy_witness = arc_runtime::struct_destroy_storage_witness_name(&owner);
        text.emit(LlvmInst::call(
            LlvmType::Void,
            &destroy_witness,
            vec![(LlvmType::Ptr, reg(format!("structslot{slot}")))],
        ));
    }
    // A STRUCT result written into this frame's storage (`return_storage`)
    // ends with the frame: its fields are released, the storage is the stack.
    for (value, owner, _) in super::return_storage::struct_result_destinations(analysis) {
        let pointer = format!("structend{cleanup}_{}", value.0);
        let owned = reg(super::return_storage::struct_result_owned(value));
        text.assign(pointer.clone(), LlvmInst::load(LlvmType::Ptr, owned));
        let destroy_witness = arc_runtime::struct_destroy_storage_witness_name(&owner);
        text.emit(LlvmInst::call(
            LlvmType::Void,
            &destroy_witness,
            vec![(LlvmType::Ptr, reg(pointer))],
        ));
    }
    struct_elements::emit_frame_end(text, module, state);
    let mut dynamic_vectors = analysis
        .dynamic_vector_defaults
        .iter()
        .copied()
        .collect::<Vec<_>>();
    dynamic_vectors.sort_by_key(|value| value.0);
    for value in dynamic_vectors {
        let pointer = format!("dynvecfree{cleanup}_{}", value.0);
        let load = LlvmInst::load(LlvmType::Ptr, reg(format!("dynvecowned{}", value.0)));
        text.assign(pointer.clone(), load);
        let value_ty = analysis.values.get(&value);
        if let Some(ty) = value_ty
            && struct_elements::mixed_row_type(module, ty).is_some()
        {
            let count = format!("dynvecfreelen{cleanup}_{}", value.0);
            text.assign(
                count.clone(),
                LlvmInst::load(LlvmType::I64, reg(format!("dynveclen{}", value.0))),
            );
            struct_elements::emit_mixed_free(text, module, ty, &reg(pointer), &reg(count), state);
        } else if let Some(Type::Vector { element, .. }) = value_ty
            && let Some(owner) = struct_owner(module, element)
        {
            let count = format!("dynvecfreelen{cleanup}_{}", value.0);
            text.assign(
                count.clone(),
                LlvmInst::load(LlvmType::I64, reg(format!("dynveclen{}", value.0))),
            );
            struct_elements::emit_dynamic_free(text, &owner, reg(pointer), reg(count));
        } else {
            free(text, pointer);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_checked_integer_op(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    operator: &str,
    left: ValueId,
    right: Option<ValueId>,
    left_ty: &Type,
    right_ty: &Type,
    ty: &Type,
    state: &mut EmissionState,
) {
    let intrinsic = checked_intrinsic_name(ty, operator).expect("validated checked intrinsic");
    let llvm_ty = llvm_type(ty).expect("validated integer type");
    let (left_operand, right_operand) = if operator == "Minus" && right.is_none() {
        (
            LlvmOperand::int(0),
            coerce_to_type(text, module, left, left_ty, ty),
        )
    } else {
        (
            coerce_to_type(text, module, left, left_ty, ty),
            coerce_to_type(text, module, right.expect("binary op right"), right_ty, ty),
        )
    };
    let dest = destination.0;
    let reg = LlvmOperand::reg;
    let width = llvm_ty;
    let result = LlvmType::struct_of([width.clone(), LlvmType::I1]);
    let (lhs, rhs) = (left_operand, right_operand);
    let args = vec![(width.clone(), lhs.clone()), (width.clone(), rhs.clone())];
    text.assign(
        format!("ov{dest}"),
        LlvmInst::call(result.clone(), intrinsic, args),
    );
    text.assign(
        format!("v{dest}"),
        LlvmInst::extract(result.clone(), reg(format!("ov{dest}")), 0),
    );
    text.assign(
        format!("ovf{dest}"),
        LlvmInst::extract(result, reg(format!("ov{dest}")), 1),
    );
    // The exact result, as the interpreter reports it: BN integers are at
    // most 64 bits, so +, - and * of two of them fit i128.
    let extend = if is_unsigned(ty) {
        CastOp::ZExt
    } else {
        CastOp::SExt
    };
    let exact_op = match operator {
        "Plus" => crate::ir::BinaryOp::Add,
        "Minus" => crate::ir::BinaryOp::Sub,
        _ => crate::ir::BinaryOp::Mul,
    };
    text.assign(
        format!("ovl{dest}"),
        LlvmInst::cast(extend, width.clone(), lhs, LlvmType::I128),
    );
    text.assign(
        format!("ovr{dest}"),
        LlvmInst::cast(extend, width, rhs, LlvmType::I128),
    );
    let exact = LlvmInst::binary(
        exact_op,
        LlvmType::I128,
        reg(format!("ovl{dest}")),
        reg(format!("ovr{dest}")),
    );
    text.assign(format!("ovexact{dest}"), exact);
    let ok = take_continuation(block_id, state);
    emit_overflow_trap(
        text,
        block_id,
        state,
        &LlvmOperand::reg(format!("ovf{dest}")),
        ok,
        &LlvmOperand::reg(format!("ovexact{dest}")),
        ty,
    );
}

pub(crate) fn checked_intrinsic_name(ty: &Type, operator: &str) -> Option<&'static str> {
    let signed = !is_unsigned(ty);
    match (operator, signed, llvm_type(ty)?) {
        ("Plus", true, LlvmType::I8) => Some("llvm.sadd.with.overflow.i8"),
        ("Plus", true, LlvmType::I16) => Some("llvm.sadd.with.overflow.i16"),
        ("Plus", true, LlvmType::I32) => Some("llvm.sadd.with.overflow.i32"),
        ("Plus", true, LlvmType::I64) => Some("llvm.sadd.with.overflow.i64"),
        ("Plus", false, LlvmType::I8) => Some("llvm.uadd.with.overflow.i8"),
        ("Plus", false, LlvmType::I16) => Some("llvm.uadd.with.overflow.i16"),
        ("Plus", false, LlvmType::I32) => Some("llvm.uadd.with.overflow.i32"),
        ("Plus", false, LlvmType::I64) => Some("llvm.uadd.with.overflow.i64"),
        ("Minus", true, LlvmType::I8) => Some("llvm.ssub.with.overflow.i8"),
        ("Minus", true, LlvmType::I16) => Some("llvm.ssub.with.overflow.i16"),
        ("Minus", true, LlvmType::I32) => Some("llvm.ssub.with.overflow.i32"),
        ("Minus", true, LlvmType::I64) => Some("llvm.ssub.with.overflow.i64"),
        ("Minus", false, LlvmType::I8) => Some("llvm.usub.with.overflow.i8"),
        ("Minus", false, LlvmType::I16) => Some("llvm.usub.with.overflow.i16"),
        ("Minus", false, LlvmType::I32) => Some("llvm.usub.with.overflow.i32"),
        ("Minus", false, LlvmType::I64) => Some("llvm.usub.with.overflow.i64"),
        ("Star" | "Multiply", true, LlvmType::I8) => Some("llvm.smul.with.overflow.i8"),
        ("Star" | "Multiply", true, LlvmType::I16) => Some("llvm.smul.with.overflow.i16"),
        ("Star" | "Multiply", true, LlvmType::I32) => Some("llvm.smul.with.overflow.i32"),
        ("Star" | "Multiply", true, LlvmType::I64) => Some("llvm.smul.with.overflow.i64"),
        ("Star" | "Multiply", false, LlvmType::I8) => Some("llvm.umul.with.overflow.i8"),
        ("Star" | "Multiply", false, LlvmType::I16) => Some("llvm.umul.with.overflow.i16"),
        ("Star" | "Multiply", false, LlvmType::I32) => Some("llvm.umul.with.overflow.i32"),
        ("Star" | "Multiply", false, LlvmType::I64) => Some("llvm.umul.with.overflow.i64"),
        _ => None,
    }
}

/// The overflow-checking intrinsic of an integer `operator` on `ty`.
pub(crate) fn checked_intrinsic(ty: &Type, operator: &str) -> Option<crate::ir::Intrinsic> {
    let width = llvm_type(ty)?;
    Some(crate::runtime_abi::overflow(
        checked_intrinsic_name(ty, operator)?,
        width,
    ))
}

/// The `icmp` predicate of a BN comparison; `ty` decides signedness.
pub(crate) fn integer_compare_cond(operator: &str, ty: &Type) -> crate::ir::ICmpCond {
    use crate::ir::ICmpCond::{Eq, Ne, Sge, Sgt, Sle, Slt, Uge, Ugt, Ule, Ult};
    match (operator, is_unsigned(ty)) {
        ("Less", false) => Slt,
        ("Less", true) => Ult,
        ("LessEqual", false) => Sle,
        ("LessEqual", true) => Ule,
        ("Greater", false) => Sgt,
        ("Greater", true) => Ugt,
        ("GreaterEqual", false) => Sge,
        ("GreaterEqual", true) => Uge,
        ("Equal" | "Assign", _) => Eq,
        ("NotEqual", _) => Ne,
        _ => unreachable!("validated integer comparison"),
    }
}

/// The `fcmp` predicate of a BN comparison. IEEE 754: every ordered
/// comparison with `NAN` is false and `<>` is true, as in `bni`; so `<>` is
/// `une` (unordered or not equal), not `one`.
pub(crate) fn float_compare_cond(operator: &str) -> crate::ir::FCmpCond {
    use crate::ir::FCmpCond::{Oeq, Oge, Ogt, Ole, Olt, Une};
    match operator {
        "Less" => Olt,
        "LessEqual" => Ole,
        "Greater" => Ogt,
        "GreaterEqual" => Oge,
        "Equal" | "Assign" => Oeq,
        "NotEqual" => Une,
        _ => unreachable!("validated float comparison"),
    }
}
