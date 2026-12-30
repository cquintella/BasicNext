// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Lowering of scalar instructions (constants, stores, copies, unary and binary
// operators, casts) with constant propagation through the block state.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
#[path = "emission_tail.rs"]
mod emission_tail;
use emission_tail::lower_scalar_instruction_tail;

pub(crate) fn lower_scalar_instruction(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    block_state: &mut BlockState,
    state: &mut EmissionState,
) -> Result<(), String> {
    if arc_ops::lower_ownership_instruction(
        text,
        module,
        function,
        block_id,
        instruction,
        analysis,
        symbols,
        block_state,
        state,
    ) {
        return Ok(());
    }
    match instruction {
        Instruction::Constant {
            destination,
            value,
            ty,
            ..
        } => match value {
            Constant::Integer(value) => {
                let parsed = parse_integer(value).expect("validated integer constant");
                let constant = ConstantValue::Integer(parsed, integer_kind(ty));
                emit_constant_assignment(text, *destination, ty, &constant);
                block_state.constants.insert(*destination, constant);
            }
            Constant::Float(value) => {
                let parsed = parse_float_constant(value).expect("validated float constant");
                block_state.constants.insert(
                    *destination,
                    typed_constant(ConstantValue::Float(parsed), ty),
                );
                emit_constant_assignment(text, *destination, ty, &ConstantValue::Float(parsed));
            }
            Constant::Boolean(value) => {
                block_state
                    .constants
                    .insert(*destination, ConstantValue::Boolean(*value));
                define_boolean(text, analysis, *destination, *value);
            }
            Constant::String(value) => {
                block_state
                    .constants
                    .insert(*destination, ConstantValue::String(value.clone()));
                let global = string_global(&function.name, destination.0);
                text.assign(
                    format!("v{}", destination.0),
                    crate::layout::string_payload_address(&global),
                );
            }
            Constant::Function(name) => {
                if module
                    .functions
                    .iter()
                    .any(|function| function.name == *name)
                {
                    let symbol = llvm_function_symbol(name);
                    let select = I::select(O::bool(true), T::Ptr, O::global(symbol), O::null());
                    text.assign(format!("v{}", destination.0), select);
                }
            }
            Constant::HostArgs | Constant::Type(_) | Constant::HostConsole => {}
            Constant::NotAvailable => {
                let (dest, na) = (destination.0, T::struct_of([T::I1, T::Double]));
                text.assign(
                    format!("na{dest}"),
                    I::insert(na.clone(), O::undef(), T::I1, O::bool(true), 0),
                );
                text.assign(
                    format!("v{dest}"),
                    I::insert(na, O::reg(format!("na{dest}")), T::Double, O::float(0.0), 1),
                );
            }
            Constant::Null => {
                if let Type::Alternative(members) = ty
                    && crate::layout::AlternativeLayout::of(members)
                        == Some(crate::layout::AlternativeLayout::Region)
                {
                    let _ = alternatives::null_region(text, &format!("v{}", destination.0));
                } else {
                    text.assign(
                        format!("v{}", destination.0),
                        I::cast(CastOp::IntToPtr, T::I64, O::int(0), T::Ptr),
                    );
                }
            }
            // `EOF` is the `@.bn_eof` sentinel, the value `INPUT` reads at end
            // of input.
            Constant::EndOfFile => {
                text.assign(
                    format!("v{}", destination.0),
                    crate::layout::string_payload_address(".bn_eof"),
                );
            }
        },
        Instruction::Phi {
            destination,
            incoming,
            ty,
            ..
        } => {
            let llvm_ty = llvm_type(ty).expect("validated Phi type");
            state
                .control_flow
                .defer_phi(text.position(), *destination, llvm_ty, incoming);
        }
        Instruction::Default {
            destination, ty, ..
        } if struct_elements::elements(module, ty).is_some() => {
            let Some(elements) = struct_elements::elements(module, ty) else {
                unreachable!()
            };
            elements.emit_default(text, module, destination.0, state);
            super::run_exits::emit_check(text, block_id, state);
        }
        Instruction::Default {
            destination, ty, ..
        } if vectors::nest(ty).is_some() => {
            let Type::Vector { element, .. } = ty else {
                unreachable!("validated nested vector default type");
            };
            let Some(nest) = vectors::nest(ty) else {
                unreachable!()
            };
            nest.emit_default(text, destination.0, element, state);
        }
        Instruction::Default {
            destination,
            ty,
            dimensions,
            dynamic_dimensions,
            ..
        } if dimensions.is_empty() && dynamic_dimensions.len() == 1 => {
            let Type::Vector { element, .. } = ty else {
                unreachable!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_dynamic_default_type")
                );
            };
            let dest = destination.0;
            let dim_id = dynamic_dimensions[0];
            let dim_ty = analysis.values.get(&dim_id).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_dynamic_dimension_type",)
                )
            });
            let dim_llvm = llvm_type(dim_ty).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_dynamic_dimension_llvm_type",)
                )
            });
            let dim_op = O::reg(format!("v{}", dim_id.0));

            let wide_op = if dim_llvm == T::I128 {
                dim_op.clone()
            } else {
                let op = if is_unsigned(dim_ty) {
                    CastOp::ZExt
                } else {
                    CastOp::SExt
                };
                text.assign(
                    format!("dynvecwide{dest}"),
                    I::cast(op, dim_llvm.clone(), dim_op.clone(), T::I128),
                );
                O::reg(format!("dynvecwide{dest}"))
            };

            // Check if dimension < 0 -> trap INVALID_VECTOR_DIMENSION
            let is_neg = I::icmp(ICmpCond::Slt, T::I128, wide_op.clone(), O::int(0));
            text.assign(format!("dynvecneg{dest}"), is_neg);
            let ok_label = format!("dynvecok{dest}");
            let neg_op = O::reg(format!("dynvecneg{dest}"));
            traps::emit_trap(
                text,
                block_id,
                state,
                &neg_op,
                ok_label,
                bn_diag::DiagId::INVALID_VECTOR_DIMENSION,
                vec![(
                    "message",
                    Fact::Text(
                        bn_catalog::text(
                            "llvm",
                            "msg.vector_dimension_must_be_a_non_negative_size",
                        )
                        .into(),
                    ),
                )],
            );

            // Check if dimension > i32::MAX -> trap NUMERIC_OVERFLOW
            let is_too_large =
                I::icmp(ICmpCond::Sgt, T::I128, wide_op, O::int(i64::from(i32::MAX)));
            text.assign(format!("dynvecbig{dest}"), is_too_large);
            let fits_label = format!("dynvecfits{dest}");
            let big_op = O::reg(format!("dynvecbig{dest}"));
            traps::emit_trap(
                text,
                block_id,
                state,
                &big_op,
                fits_label,
                bn_diag::DiagId::NUMERIC_OVERFLOW,
                vec![(
                    "operation",
                    Fact::Text(bn_diag::trap_texts::CONVERTING_TO_INTEGER.into()),
                )],
            );

            // Coerce/cast to i32 for fat pointer and i64 for byte size
            let len_i32 = if dim_llvm == T::I32 {
                dim_op.clone()
            } else if dim_llvm == T::I64 {
                let tr = I::cast(CastOp::Trunc, T::I64, dim_op.clone(), T::I32);
                text.assign(format!("dynveclen32_{dest}"), tr);
                O::reg(format!("dynveclen32_{dest}"))
            } else {
                let ext = I::cast(CastOp::ZExt, dim_llvm.clone(), dim_op.clone(), T::I32);
                text.assign(format!("dynveclen32_{dest}"), ext);
                O::reg(format!("dynveclen32_{dest}"))
            };

            let len_i64 = if dim_llvm == T::I64 {
                dim_op
            } else {
                let ext = I::cast(CastOp::ZExt, T::I32, len_i32.clone(), T::I64);
                text.assign(format!("dynveclen64_{dest}"), ext);
                O::reg(format!("dynveclen64_{dest}"))
            };

            let struct_elem_owner = struct_owner(module, element);
            let elem_bytes = if let Some(owner) = &struct_elem_owner {
                struct_elements::dynamic_element_stride(module, owner)
            } else {
                u64::from(
                    llvm_storage_layout(module, element)
                        .unwrap_or_else(|| {
                            panic!(
                                "{}",
                                bn_catalog::text("llvm", "msg.validated_vector_element_type")
                            )
                        })
                        .0,
                )
            };

            // Free any previous buffer owned by this Default site (e.g. inside a loop)
            let owned_slot = O::reg(format!("dynvecowned{dest}"));
            let prev_ptr = format!("dynvecprev{dest}");
            text.assign(&prev_ptr, I::load(T::Ptr, owned_slot.clone()));
            if let Some(owner) = &struct_elem_owner {
                let len_slot = O::reg(format!("dynveclen{dest}"));
                let prev_len = format!("dynvecprevlen{dest}");
                text.assign(&prev_len, I::load(T::I64, len_slot.clone()));
                struct_elements::emit_dynamic_free(text, owner, O::reg(prev_ptr), O::reg(prev_len));
                text.emit(I::store(T::I64, O::int(0), len_slot));
            } else {
                text.emit(I::call(T::Void, "free", vec![(T::Ptr, O::reg(prev_ptr))]));
            }
            text.emit(I::store(T::Ptr, O::null(), owned_slot.clone()));

            // Allocate zero-initialized buffer on the heap via calloc(len_i64, elem_bytes)
            text.assign(
                format!("dynvecbuf{dest}"),
                I::call(
                    T::Ptr,
                    "calloc",
                    vec![(T::I64, len_i64.clone()), (T::I64, O::uint(elem_bytes))],
                ),
            );
            let buf_reg = O::reg(format!("dynvecbuf{dest}"));
            let has_len = I::icmp(ICmpCond::Sgt, T::I64, len_i64.clone(), O::int(0));
            let is_null = I::icmp(ICmpCond::Eq, T::Ptr, buf_reg.clone(), O::null());
            text.assign(format!("dynveclenpos{dest}"), has_len);
            text.assign(format!("dynvecnull{dest}"), is_null);
            let alloc_failed = I::binary(
                BinaryOp::And,
                T::I1,
                O::reg(format!("dynveclenpos{dest}")),
                O::reg(format!("dynvecnull{dest}")),
            );
            text.assign(format!("dynvecoom{dest}"), alloc_failed);
            let alloc_ok_label = format!("dynvecallocok{dest}");
            traps::emit_trap(
                text,
                block_id,
                state,
                &O::reg(format!("dynvecoom{dest}")),
                alloc_ok_label,
                bn_diag::DiagId::ALLOCATION_TOO_LARGE,
                vec![(
                    "detail",
                    Fact::Text(bn_catalog::text("llvm", "msg.vector_allocation_failed").into()),
                )],
            );
            text.emit(I::store(T::Ptr, buf_reg.clone(), owned_slot));

            // calloc's zero bits are the default of every admitted element
            // except pointer defaults (empty STRING, UTC TIMEZONE) and STRUCT
            // (link element pointers to inline bytes and run each element's
            // default).
            if let Some(owner) = &struct_elem_owner {
                text.emit(I::store(
                    T::I64,
                    len_i64.clone(),
                    O::reg(format!("dynveclen{dest}")),
                ));
                struct_elements::emit_dynamic_default(
                    text, module, owner, dest, &buf_reg, &len_i64, state,
                );
            } else if crate::type_names::is_net_endpoint_type(element) {
                let tag = format!("dynvecdefendpoint{dest}");
                let value_name = format!("{tag}_value");
                crate::layout::emit_endpoint_default(text, &tag, &value_name);
                let value = O::reg(&value_name);
                super::counted_loop::emit_loop_to(text, state, &tag, &len_i64, |text, _, at| {
                    let slot = format!("{tag}_slot");
                    text.assign(
                        &slot,
                        I::gep(
                            crate::layout::vector_ty(),
                            buf_reg.clone(),
                            vec![(T::I64, at.clone())],
                        ),
                    );
                    text.emit(I::store(
                        crate::layout::vector_ty(),
                        value.clone(),
                        O::reg(slot),
                    ));
                });
            } else if let Some(global) = crate::layout::default_payload_global(element) {
                let tag = format!("dynvecdefptr{dest}");
                super::counted_loop::emit_loop_to(text, state, &tag, &len_i64, |text, _, at| {
                    let slot = format!("{tag}_slot");
                    text.assign(
                        &slot,
                        I::gep(T::Ptr, buf_reg.clone(), vec![(T::I64, at.clone())]),
                    );
                    text.emit(I::store(
                        T::Ptr,
                        crate::layout::string_payload(global),
                        O::reg(slot),
                    ));
                });
            }

            // Construct fat vector { ptr, i32 }
            let fat = T::struct_of([T::Ptr, T::I32]);
            let pointer = O::reg(format!("dynvecbuf{dest}"));
            text.assign(
                format!("dynvecfat0_{dest}"),
                I::insert(fat.clone(), O::undef(), T::Ptr, pointer, 0),
            );
            text.assign(
                format!("v{dest}"),
                I::insert(
                    fat,
                    O::reg(format!("dynvecfat0_{dest}")),
                    T::I32,
                    len_i32,
                    1,
                ),
            );
        }
        Instruction::Default {
            destination,
            ty,
            dimensions,
            ..
        } if !dimensions.is_empty() => {
            let Type::Vector { element, .. } = ty else {
                unreachable!("validated multidimensional default type");
            };
            let element_llvm = llvm_type(element).unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_vector_element_type",)
                )
            });
            let element_ty = element_llvm.clone();
            let len = dimensions[0];
            let dest = destination.0;
            let array = T::Array(len, Box::new(element_ty.clone()));
            let base = O::reg(format!("vecdefault{dest}"));
            let at = |index: usize| {
                let index = O::int(i64::try_from(index).expect("vector length fits i64"));
                vec![(T::I32, O::int(0)), (T::I32, index)]
            };
            text.entry_alloca(format!("vecdefault{dest}"), array.clone());
            if crate::type_names::is_net_endpoint_type(element) {
                let (array_ty, base_ptr) = (array.clone(), base.clone());
                let tag = format!("vecdefendpoint{dest}");
                let value_name = format!("{tag}_value");
                crate::layout::emit_endpoint_default(text, &tag, &value_name);
                let value = O::reg(&value_name);
                super::counted_loop::emit_counted_loop(text, state, &tag, len, |text, _, at| {
                    let slot = format!("{tag}_slot");
                    text.assign(
                        &slot,
                        I::gep(
                            array_ty.clone(),
                            base_ptr.clone(),
                            vec![(T::I32, O::int(0)), (T::I64, at.clone())],
                        ),
                    );
                    text.emit(I::store(
                        crate::layout::vector_ty(),
                        value.clone(),
                        O::reg(slot),
                    ));
                });
            } else if let Some(global) = crate::layout::default_payload_global(element) {
                // STRING and TIMEZONE elements default as their scalar
                // values do (empty string, UTC): one loop stores the payload.
                let (array_ty, base_ptr) = (array.clone(), base.clone());
                let tag = format!("vecdefptr{dest}");
                super::counted_loop::emit_counted_loop(text, state, &tag, len, |text, _, at| {
                    let slot = format!("{tag}_slot");
                    text.assign(
                        &slot,
                        I::gep(
                            array_ty.clone(),
                            base_ptr.clone(),
                            vec![(T::I32, O::int(0)), (T::I64, at.clone())],
                        ),
                    );
                    text.emit(I::store(
                        T::Ptr,
                        crate::layout::string_payload(global),
                        O::reg(slot),
                    ));
                });
            } else {
                // Every other element defaults to all-zero bits (0, 0.0,
                // null, an empty handle or status): one store of the array.
                match element_llvm {
                    T::I1 | T::I8 | T::I16 | T::I32 | T::I64 | T::Float | T::Double | T::Ptr => {}
                    other
                        if crate::layout::is_one_of(
                            &other,
                            &[
                                crate::layout::handle_result_ty(),
                                crate::layout::status_pointer_ty(),
                                crate::layout::status_endpoint_ty(),
                                crate::layout::vector_ty(),
                            ],
                        ) => {}
                    _ => unreachable!(
                        "{}",
                        bn_catalog::text("llvm", "msg.validated_vector_element_type")
                    ),
                }
                vectors::emit_zero(text, &array, base.clone());
            }
            text.assign(format!("vecdefaultptr{dest}"), I::gep(array, base, at(0)));
            let fat = T::struct_of([T::Ptr, T::I32]);
            let pointer = O::reg(format!("vecdefaultptr{dest}"));
            text.assign(
                format!("vecdefaultfat{dest}"),
                I::insert(fat.clone(), O::undef(), T::Ptr, pointer, 0),
            );
            let length = O::int(i64::try_from(len).map_err(|error| error.to_string())?);
            text.assign(
                format!("v{dest}"),
                I::insert(
                    fat,
                    O::reg(format!("vecdefaultfat{dest}")),
                    T::I32,
                    length,
                    1,
                ),
            );
        }
        Instruction::Default {
            destination, ty, ..
        } => match llvm_type(ty).expect("validated default type") {
            layout if layout == crate::general_alternative::layout() => {
                general_alternative::emit_default(
                    text,
                    *destination,
                    general_alternative(ty).expect("general alternative default"),
                );
            }
            T::I1 => define_boolean(text, analysis, *destination, false),
            layout @ (T::I8 | T::I16 | T::I32 | T::I64) => {
                let add = I::binary(BinaryOp::Add, layout, O::int(0), O::int(0));
                text.assign(format!("v{}", destination.0), add);
            }
            layout @ (T::Float | T::Double) => {
                let fadd = I::binary(BinaryOp::FAdd, layout, O::float(0.0), O::float(0.0));
                text.assign(format!("v{}", destination.0), fadd);
            }
            T::Ptr => {
                // A STRING or TIMEZONE default is its immortal payload,
                // including inside a STRUCT `$default`. The calloc below is
                // the STRUCT (or class) value itself; applying it to a STRING
                // field yields a zeroed header, and releasing that field traps.
                let value = if let Some(global) = crate::layout::default_payload_global(ty) {
                    crate::layout::string_payload_address(global)
                } else if function.kind == FunctionKind::Default {
                    // The STRUCT is built in the zeroed storage its caller
                    // passed (`return_storage`), and returned in place.
                    let storage = O::reg(super::return_storage::RETURN_STORAGE_PARAM);
                    I::select(O::bool(true), T::Ptr, storage, O::null())
                } else {
                    crate::layout::string_payload_address(".bn_empty")
                };
                text.assign(format!("v{}", destination.0), value);
            }
            layout if layout == crate::layout::optional_float_ty() => {
                emit_optional_float_default(text, *destination);
            }
            layout
                if layout == crate::layout::vector_ty()
                    && crate::type_names::is_net_endpoint_type(ty) =>
            {
                crate::layout::emit_endpoint_default(
                    text,
                    &format!("vecdefendpoint{}", destination.0),
                    &format!("v{}", destination.0),
                );
            }
            // An aggregate default: every field zero or null, built field by
            // field as `RETURN` builds it (`%<prefix>0_` … then `%v`).
            layout
                if crate::layout::is_one_of(
                    &layout,
                    &[
                        crate::layout::vector_ty(),
                        crate::layout::region_ty(),
                        crate::layout::handle_result_ty(),
                        crate::layout::status_pointer_ty(),
                        crate::layout::status_endpoint_ty(),
                    ],
                ) =>
            {
                let dest = destination.0;
                let prefix = if crate::layout::is_one_of(
                    &layout,
                    &[crate::layout::vector_ty(), crate::layout::region_ty()],
                ) {
                    "vec"
                } else if layout == crate::layout::handle_result_ty() {
                    "errdef"
                } else if layout == crate::layout::status_pointer_ty() {
                    "ptrdef"
                } else {
                    "epdef"
                };
                let aggregate = layout.clone();
                let T::Struct(fields) = aggregate.clone() else {
                    unreachable!("aggregate layout");
                };
                let default_absent =
                    matches!(ty, Type::Alternative(members) if status_or_null(members));
                let mut previous = O::undef();
                for (index, field) in fields.iter().enumerate() {
                    let zero = match field {
                        T::I1 => O::bool(index == 0 && default_absent),
                        T::Ptr => O::null(),
                        _ => O::int(0),
                    };
                    let name = if index + 1 == fields.len() {
                        format!("v{dest}")
                    } else if layout == crate::layout::vector_ty() {
                        format!("{prefix}{dest}")
                    } else {
                        format!("{prefix}{index}_{dest}")
                    };
                    text.assign(
                        name.clone(),
                        I::insert(aggregate.clone(), previous, field.clone(), zero, index),
                    );
                    previous = O::reg(name);
                }
            }
            _ => unreachable!("validated scalar default type"),
        },
        Instruction::Store {
            symbol,
            value,
            previous,
            ..
        } => {
            let value_ty = analysis
                .values
                .get(value)
                .expect("validated stored value type");
            let slot_ty = analysis.symbols.get(symbol).unwrap_or(value_ty);
            let value_llvm = llvm_type(value_ty).expect("validated store LLVM type");
            let slot_llvm = llvm_type(slot_ty).expect("validated slot LLVM type");
            let operand = if let Some(owner) = struct_owner(module, slot_ty) {
                // The slot owns fixed storage reserved at function entry
                // (`functions.rs`); a store copies the value into it, so a loop
                // never grows the stack.
                let storage = format!("structslot{}", symbols[symbol]);
                vectors::emit_struct_replacement(
                    text,
                    module,
                    &owner,
                    O::reg(&storage),
                    O::reg(format!("v{}", value.0)),
                    *previous,
                    state,
                );
                O::reg(&storage)
            } else if slot_llvm == crate::layout::optional_float_ty()
                && matches!(value_llvm, T::Float | T::Double)
            {
                let optional_value = coerce_to_type(
                    text,
                    module,
                    *value,
                    value_ty,
                    &Type::Float(FloatType::Float64),
                );
                let optional = T::struct_of([T::I1, T::Double]);
                let tag = O::reg(format!("optstoretag{}", value.0));
                text.assign(
                    format!("optstoretag{}", value.0),
                    I::insert(optional.clone(), O::undef(), T::I1, O::bool(false), 0),
                );
                text.assign(
                    format!("optstore{}", value.0),
                    I::insert(optional, tag, T::Double, optional_value, 1),
                );
                O::reg(format!("optstore{}", value.0))
            } else if slot_llvm == T::I1 {
                i1_operand(text, analysis, state, *value)
            } else if value_llvm == crate::layout::region_ty()
                && slot_llvm == crate::layout::vector_ty()
            {
                casts::emit_pointer_void_restore(
                    text,
                    block_id,
                    &format!("store{}", value.0),
                    O::reg(format!("v{}", value.0)),
                    slot_ty,
                    state,
                )
            } else if value_llvm != slot_llvm || value_ty != slot_ty {
                coerce_to_type(text, module, *value, value_ty, slot_ty)
            } else {
                O::reg(format!("v{}", value.0))
            };
            let slot = symbols[symbol];
            if previous.is_some() && arc_ops::holds_references(module, slot_ty) {
                let (storage, kept, binding) = (
                    O::reg(format!("vstore{slot}")),
                    O::reg(format!("vprev{slot}")),
                    O::reg(format!("s{slot}")),
                );
                vectors::emit_vector_keep_previous(
                    text,
                    module,
                    (&storage, &kept, &binding),
                    slot_ty,
                );
            }
            // Explicit ownership: the write gives back the previous content
            // (the IR releases it) and stores a value it owns.
            let alternative_struct = crate::alternative_structs::member(module, slot_ty);
            let operand = if let Some((_, owner)) = &alternative_struct {
                crate::alternative_structs::replace(
                    text,
                    module,
                    owner,
                    slot_ty,
                    O::reg(format!("structslot{slot}")),
                    O::reg(format!("s{slot}")),
                    operand,
                    *previous,
                )
            } else {
                operand
            };
            if let Some(previous) = previous
                .filter(|_| struct_owner(module, slot_ty).is_none() && alternative_struct.is_none())
            {
                crate::ir::InstSink::assign(
                    text,
                    format!("v{}", previous.0),
                    crate::ir::LlvmInst::load(slot_llvm.clone(), O::reg(format!("s{slot}"))),
                );
            }
            let operand = if function.weak_symbols.contains(symbol) {
                arc_ops::weak_store_operand(text, &operand, state)
            } else {
                vectors::emit_binding_copy(
                    text,
                    module,
                    &O::reg(format!("vstore{slot}")),
                    &operand,
                    slot_ty,
                )
                .unwrap_or(operand)
            };
            text.emit(I::store(slot_llvm, operand, O::reg(format!("s{slot}"))));
            if analysis.released_symbols.contains(symbol) {
                text.emit(I::store(T::I1, O::bool(true), live_flag(*symbol)));
            }
            if let Some(value) = block_state.constants.get(value).cloned() {
                block_state.bindings.insert(*symbol, value);
            } else {
                block_state.bindings.remove(symbol);
            }
        }
        Instruction::Load {
            destination,
            symbol,
            ty,
            ..
        } => lower_load(
            text,
            module,
            block_id,
            function,
            analysis,
            symbols,
            block_state,
            *destination,
            *symbol,
            ty,
            true,
            state,
        ),
        Instruction::Copy {
            destination,
            source,
            ty,
            ..
        } => {
            if let Some(value) = block_state.constants.get(source).cloned() {
                let value = typed_constant(value, ty);
                block_state.constants.insert(*destination, value.clone());
                emit_constant_value_analyzed(text, analysis, *destination, ty, &value);
            } else {
                block_state.constants.remove(destination);
                match llvm_type(ty).expect("validated copy type") {
                    T::I1 => {
                        define_boolean_from(text, analysis, state, *destination, *source);
                    }
                    layout @ (T::I8 | T::I16 | T::I32 | T::I64) => {
                        let copy = I::binary(
                            BinaryOp::Add,
                            layout,
                            O::int(0),
                            O::reg(format!("v{}", source.0)),
                        );
                        text.assign(format!("v{}", destination.0), copy);
                    }
                    layout @ (T::Float | T::Double) => {
                        let copy = I::binary(
                            BinaryOp::FAdd,
                            layout,
                            float_additive_identity(),
                            O::reg(format!("v{}", source.0)),
                        );
                        text.assign(format!("v{}", destination.0), copy);
                    }
                    T::Ptr => {
                        let copy = I::gep(
                            T::I8,
                            O::reg(format!("v{}", source.0)),
                            vec![(T::I64, O::int(0))],
                        );
                        text.assign(format!("v{}", destination.0), copy);
                    }
                    layout if layout == crate::layout::handle_result_ty() => {
                        // Pure SSA value copy; explicit ownership belongs to `Retain`.
                        let source = O::reg(format!("v{}", source.0));
                        text.assign(
                            format!("v{}", destination.0),
                            I::select(O::bool(true), layout, source.clone(), source),
                        );
                    }
                    _ => unreachable!("validated copy type"),
                }
            }
        }
        Instruction::Unary {
            destination,
            operator,
            operand,
            ty,
            ..
        } => {
            if let Some(result) =
                fold_unary(operator.as_str(), block_state.constants.get(operand), ty)
            {
                block_state.constants.insert(*destination, result.clone());
                emit_constant_value(text, *destination, ty, &result);
                return Ok(());
            }
            block_state.constants.remove(destination);
            match (operator, llvm_type(ty).expect("validated unary LLVM type")) {
                (bn_ir::UnaryOp::Plus, T::I8 | T::I16 | T::I32 | T::I64) => {
                    let operand_ty = analysis.values.get(operand).unwrap_or(ty);
                    let operand_op = coerce_to_type(text, module, *operand, operand_ty, ty);
                    let layout = llvm_type(ty).expect("validated integer unary type");
                    let plus = I::binary(BinaryOp::Add, layout, O::int(0), operand_op);
                    text.assign(format!("v{}", destination.0), plus);
                }
                (bn_ir::UnaryOp::Minus, T::I8 | T::I16 | T::I32 | T::I64) => {
                    let operand_ty = analysis.values.get(operand).unwrap_or(ty);
                    emit_checked_integer_op(
                        text,
                        module,
                        block_id,
                        *destination,
                        "Minus",
                        *operand,
                        None,
                        operand_ty,
                        ty,
                        ty,
                        state,
                    );
                }
                (
                    sign @ (bn_ir::UnaryOp::Plus | bn_ir::UnaryOp::Minus),
                    layout @ (T::Float | T::Double),
                ) => {
                    let op = if *sign == bn_ir::UnaryOp::Plus {
                        BinaryOp::FAdd
                    } else {
                        BinaryOp::FSub
                    };
                    let value = I::binary(
                        op,
                        layout,
                        float_additive_identity(),
                        O::reg(format!("v{}", operand.0)),
                    );
                    text.assign(format!("v{}", destination.0), value);
                }
                (bn_ir::UnaryOp::Not, T::I1) => {
                    let not = I::binary(
                        BinaryOp::Xor,
                        T::I1,
                        O::int(1),
                        O::reg(format!("v{}", operand.0)),
                    );
                    text.assign(format!("v{}", destination.0), not);
                }
                (bn_ir::UnaryOp::Not, T::I8 | T::I16 | T::I32 | T::I64) => {
                    emit_integer_not(text, block_id, *destination, *operand, ty, state);
                }
                _ => unreachable!("validated unary operator"),
            }
        }
        Instruction::Binary {
            destination,
            operator,
            left,
            right,
            ty,
            ..
        } => {
            let operator_name = operator.as_str();
            if let Some(result) = fold_binary(
                operator_name,
                block_state.constants.get(left),
                block_state.constants.get(right),
                ty,
            ) {
                block_state.constants.insert(*destination, result.clone());
                emit_constant_value(text, *destination, ty, &result);
                return Ok(());
            }
            block_state.constants.remove(destination);
            let left_ty = analysis.values.get(left).expect("validated left type");
            let right_ty = analysis.values.get(right).expect("validated right type");
            if *operator == bn_ir::BinaryOp::Is {
                let lowered = emit_is(text, *destination, *left, left_ty, right_ty);
                assert!(lowered, "target validation accepted this IS form");
            } else if matches!(
                operator,
                bn_ir::BinaryOp::MemberEqual | bn_ir::BinaryOp::MemberNotEqual
            ) {
                crate::binary::emit_member_equality(
                    text,
                    module,
                    *destination,
                    *operator == bn_ir::BinaryOp::MemberNotEqual,
                    (value_reg(*left), left_ty),
                    (value_reg(*right), right_ty),
                    state,
                );
            } else {
                emit_runtime_binary(
                    text,
                    module,
                    block_id,
                    *destination,
                    operator_name,
                    *left,
                    *right,
                    left_ty,
                    right_ty,
                    ty,
                    analysis.consumable_string_concats.contains(destination),
                    state,
                );
            }
        }
        Instruction::Cast {
            destination,
            value,
            ty,
            ..
        } => {
            if let Some(result) = fold_cast(block_state.constants.get(value), ty) {
                block_state.constants.insert(*destination, result.clone());
                emit_constant_value(text, *destination, ty, &result);
                return Ok(());
            }
            block_state.constants.remove(destination);
            let source_ty = analysis
                .values
                .get(value)
                .expect("validated cast source type");
            if llvm_type(source_ty) == Some(crate::layout::optional_float_ty())
                && matches!(ty, Type::Float(_) | Type::FloatLiteral)
            {
                extract_optional_float(text, *destination, *value);
            } else {
                lower_cast(text, block_id, *destination, *value, source_ty, ty, state);
            }
        }
        _ => {
            return lower_scalar_instruction_tail(
                text,
                module,
                function,
                block_id,
                instruction,
                analysis,
                symbols,
                block_state,
                state,
            );
        }
    }
    Ok(())
}
