// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Lowering of `RELEASE` (heap values and HOST handles), static fields,
// object field and member stores, and class initialization.
#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::traps::{Fact, emit_trap};
use super::*;
use crate::ir::{ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};

/// The initialization flag of a class, `0` before its first use: its
/// initializers are running, or they ended.
const CLASS_RUNNING: i64 = 1;
const CLASS_READY: i64 = 2;

/// STRUCT fields are inline. Crossing a class field requires loading the
/// referenced object before applying the next owner's layout.
fn field_destination(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    slot: usize,
    fields: &[bn_ir::FieldRef],
    tag: usize,
) -> O {
    let root = format!("fieldobj{tag}");
    text.assign(&root, I::load(T::Ptr, O::reg(format!("s{slot}"))));
    let mut base = O::reg(root);
    for (depth, field) in fields.iter().enumerate() {
        let offset = field_byte_offset(module, field).expect("validated member field slot");
        let address = I::gep(T::I8, base, vec![(T::I32, O::uint(u64::from(offset)))]);
        let name = format!("fieldptr{tag}_{depth}");
        text.assign(&name, address);
        base = O::reg(name);
        if let Some(next) = fields.get(depth + 1)
            && module
                .function_of_kind(bn_ir::FunctionKind::Default, &next.owner)
                .is_none()
        {
            let nested = format!("fieldobj{tag}_{depth}");
            text.assign(&nested, I::load(T::Ptr, base));
            base = O::reg(nested);
        }
    }
    base
}

/// A field whose indexed store writes through a pointer region: a native
/// pointer, a region alternative or the general alternative's region member.
fn is_region_place_field(ty: &Type) -> bool {
    is_native_pointer(ty)
        || is_region_alternative(ty)
        || crate::layout::general_region_member(ty).is_some()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_ownership_emission(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    function: &Function,
    block_id: BlockId,
    instruction: &Instruction,
    analysis: &LoweringAnalysis<'_>,
    symbols: &HashMap<SymbolId, usize>,
    block_state: &mut BlockState,
    state: &mut EmissionState,
) -> bool {
    match instruction {
        Instruction::Release { value, .. } => {
            let ty = analysis
                .values
                .get(value)
                .expect("validated release value type");
            if arc_ops::holds_references(module, ty) {
                // Explicit ownership: the IR consumes one owned reference.
                arc_ops::emit_ownership(
                    text,
                    module,
                    arc_ops::Ownership::Release,
                    ty,
                    &O::reg(format!("v{}", value.0)),
                    state,
                );
                if (function.kind == FunctionKind::ReleaseFields
                    && matches!(ty, Type::Vector { .. }))
                    || (matches!(ty, Type::Vector { .. })
                        && analysis.previous_owned_field_payloads.contains(value))
                {
                    emit_free_vector_buffer(text, module, *value, ty);
                }
            }
            if analysis.previous_owned_field_payloads.contains(value) {
                for free in crate::alternative_vectors::field_frees(
                    module,
                    ty,
                    &O::reg(format!("v{}", value.0)),
                ) {
                    text.emit(free);
                }
            }
            if analysis.previous_struct_storage.contains(value)
                && let Some(owner) = crate::alternative_structs::storage_owner(module, ty)
            {
                let dispose = arc_runtime::struct_destroy_storage_witness_name(&owner);
                let value = O::reg(format!("v{}", value.0));
                let pointer = crate::alternative_structs::payload(text, ty, &value);
                text.emit(I::call(T::Void, &dispose, vec![(T::Ptr, pointer)]));
            }
            // Values holding no counted references (scalars, Error/T OR Error
            // without references, FUNCTION, EOF, non-ARC STRUCTs/vectors,
            // uncounted handles) need no runtime work beyond EndBinding/Take.
        }
        Instruction::EnsureClass { class, .. } => {
            let flag = class_init_flag(class);
            let n = state.continuation_count;
            state.continuation_count += 1;
            let tag = format!("{}{n}", sanitize_symbol(class));
            let is = |text: &mut crate::ir::LlvmModule, name: String, value: i64| {
                let loaded = O::reg(format!("initflag{tag}"));
                text.assign(&name, I::icmp(ICmpCond::Eq, T::I8, loaded, O::int(value)));
                O::reg(name)
            };
            text.assign(format!("initflag{tag}"), I::load(T::I8, O::global(&flag)));
            let ready = is(text, format!("initready{tag}"), CLASS_READY);
            text.emit(I::cond_br(
                ready,
                format!("initdone{tag}"),
                format!("initopen{tag}"),
            ));
            state.control_flow.label(text, format!("initopen{tag}"));
            let running = is(text, format!("initrunning{tag}"), CLASS_RUNNING);
            emit_trap(
                text,
                block_id,
                state,
                &running,
                format!("initrun{tag}"),
                bn_diag::DiagId::STATIC_INITIALIZATION_CYCLE,
                vec![(
                    "message",
                    Fact::Text(bn_diag::trap_texts::static_initialization_reentered(class)),
                )],
            );
            text.emit(I::store(T::I8, O::int(CLASS_RUNNING), O::global(&flag)));
            if let Some(init) = module.function_of_kind(FunctionKind::Init, class) {
                let init = llvm_function_symbol(&init.name);
                text.emit(I::call(T::Void, &init, vec![]));
                super::run_exits::emit_check(text, block_id, state);
            }
            text.emit(I::store(T::I8, O::int(CLASS_READY), O::global(&flag)));
            text.emit(I::br(format!("initdone{tag}")));
            state.control_flow.label(text, format!("initdone{tag}"));
        }
        Instruction::LoadStatic {
            destination,
            target,
            ty,
            ..
        } => {
            let bn_ir::StaticRef { class, field } = &**target;
            block_state.constants.remove(destination);
            let llvm_ty = llvm_type(ty).expect("validated static type");
            let global = static_global_name(class, field);
            if module.static_is_weak(class, field) {
                let raw = format!("weakstatic{}", destination.0);
                text.assign(&raw, I::load(T::Ptr, O::global(global)));
                crate::weak_ref::weak_read(text, &format!("v{}", destination.0), &O::reg(raw));
                return true;
            }
            text.assign(
                format!("v{}", destination.0),
                I::load(llvm_ty, O::global(global)),
            );
        }
        Instruction::StoreStatic {
            target,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::StaticRef { class, field } = &**target;
            let llvm_ty = llvm_type(ty).expect("validated static type");
            let value_ty = analysis
                .values
                .get(value)
                .expect("validated static value type");
            let operand = coerce_to_type(text, module, *value, value_ty, ty);
            let global = static_global_name(class, field);
            if module.static_is_weak(class, field) {
                let weak = arc_ops::weak_store_operand(text, &operand, state);
                text.emit(I::store(T::Ptr, weak, O::global(global)));
                return true;
            }
            let storage = global.replacen("@bn_st_", "@bn_sv_", 1);
            if let Some(owner) = struct_owner(module, ty) {
                let bytes = class_instance_bytes(module, &owner);
                let storage = O::global(&storage);
                if let Some(previous) = previous {
                    // Preserve the old buffer descriptors until the IR releases
                    // the previous value. The destination may also be the source.
                    let snapshot = format!("v{}", previous.0);
                    let size = usize::try_from(bytes).expect("validated STRUCT size fits usize");
                    text.entry_alloca(&snapshot, T::Array(size, Box::new(T::I8)));
                    text.emit(I::call(
                        T::Void,
                        crate::runtime_abi::memmove().name,
                        vec![
                            (T::Ptr, O::reg(snapshot)),
                            (T::Ptr, storage.clone()),
                            (T::I64, O::uint(bytes)),
                            (T::I1, O::bool(false)),
                        ],
                    ));
                }
                // IR transfers the element references to the new value. The
                // witness copies only the buffers they reside in.
                let copy = arc_runtime::struct_copy_storage_witness_name(&owner);
                text.emit(I::call(
                    T::Void,
                    &copy,
                    vec![(T::Ptr, storage.clone()), (T::Ptr, operand)],
                ));
                text.emit(I::store(T::Ptr, storage, O::global(global)));
            } else {
                if previous.is_some() && arc_ops::holds_references(module, ty) {
                    let kept = global.replacen("@bn_st_", "@bn_svp_", 1);
                    let slots = (O::global(&storage), O::global(&kept), O::global(&global));
                    vectors::emit_vector_keep_previous(
                        text,
                        module,
                        (&slots.0, &slots.1, &slots.2),
                        ty,
                    );
                }
                let operand =
                    if let Some((_, owner)) = crate::alternative_structs::member(module, ty) {
                        let field = global.replacen("@bn_st_", "@bn_ss_", 1);
                        crate::alternative_structs::replace(
                            text,
                            module,
                            &owner,
                            ty,
                            O::global(field),
                            O::global(&global),
                            operand,
                            *previous,
                        )
                    } else {
                        if let Some(previous) = previous {
                            text.assign(
                                format!("v{}", previous.0),
                                I::load(llvm_ty.clone(), O::global(&global)),
                            );
                        }
                        operand
                    };
                let operand =
                    vectors::emit_binding_copy(text, module, &O::global(&storage), &operand, ty)
                        .unwrap_or(operand);
                text.emit(I::store(llvm_ty, operand, O::global(global)));
            }
        }
        Instruction::SetMember {
            object,
            member,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::MemberRef { field, .. } = &**member;
            let offset = field_byte_offset(
                module,
                field.as_ref().unwrap_or_else(|| {
                    panic!(
                        "{}",
                        bn_catalog::text("llvm", "msg.validated_member_field_reference")
                    )
                }),
            )
            .unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_member_field_slot")
                )
            });
            let value_ty = analysis
                .values
                .get(value)
                .expect("validated member value type");
            let weak = field
                .as_ref()
                .is_some_and(|field| module.field_is_weak(field));
            emit_set_member(
                text, module, *object, offset, *value, value_ty, ty, *previous, weak, state,
            );
        }
        Instruction::SetField {
            symbol,
            target,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::FieldPath { fields, .. } = &**target;
            let resolved = fields.as_ref().and_then(|fields| fields.last());
            let value_ty = analysis
                .values
                .get(value)
                .expect("validated field value type");
            let fieldptr = field_destination(
                text,
                module,
                symbols[symbol],
                fields.as_deref().expect("validated member field reference"),
                state.continuation_count,
            );
            state.continuation_count += 1;
            let llvm_ty = llvm_type(ty).expect("validated field type");
            let value_op = coerce_to_type(text, module, *value, value_ty, ty);
            if let Some(owner) = struct_owner(module, ty) {
                vectors::emit_struct_replacement(
                    text, module, &owner, fieldptr, value_op, *previous, state,
                );
            } else {
                if let Some(previous) = previous {
                    text.assign(
                        format!("v{}", previous.0),
                        I::load(llvm_ty.clone(), fieldptr.clone()),
                    );
                }
                if crate::alternative_vectors::has_field_storage(module, ty) {
                    crate::alternative_vectors::store(
                        text,
                        module,
                        fieldptr,
                        value_op,
                        ty,
                        previous.is_some(),
                    );
                } else if matches!(ty, Type::Vector { .. }) {
                    vectors::emit_vector_field_store(
                        text,
                        module,
                        fieldptr,
                        value_op,
                        ty,
                        previous.is_some(),
                        state,
                    );
                } else {
                    let value_op = if resolved.is_some_and(|field| module.field_is_weak(field)) {
                        arc_ops::weak_store_operand(text, &value_op, state)
                    } else {
                        value_op
                    };
                    text.emit(I::store(llvm_ty, value_op, fieldptr));
                }
            }
        }
        Instruction::SetFieldIndex {
            symbol,
            target,
            indices,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::FieldPath { path, fields, .. } = &**target;
            let field_ty = fields
                .as_deref()
                .and_then(|refs| refs.last())
                .zip(path.last())
                .and_then(|(field, name)| field_type(module, &field.owner, name));
            let fieldptr = field_destination(
                text,
                module,
                symbols[symbol],
                fields
                    .as_deref()
                    .expect("validated indexed field path reference"),
                state.continuation_count,
            );
            let value_ty = analysis.values.get(value).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("llvm", "msg.validated_value_type"))
            });
            if let (1, Some(field_ty)) = (indices.len(), field_ty.filter(is_region_place_field)) {
                let index = indices[0];
                let index_ty = analysis
                    .values
                    .get(&index)
                    .expect("validated indexed field index type");
                emit_region_place_set_index(
                    text,
                    module,
                    block_id,
                    &fieldptr,
                    Some(&field_ty),
                    index,
                    index_ty,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    "region",
                    state,
                );
            } else {
                emit_vector_set_indices(
                    text, module, block_id, fieldptr, indices, *value, value_ty, ty, *previous,
                    analysis, state,
                );
            }
        }
        Instruction::SetMemberIndex {
            object,
            member,
            indices,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::MemberRef { field, .. } = &**member;
            let field_ty = field_type(module, &member.owner, &member.name);
            let offset = field_byte_offset(
                module,
                field.as_ref().unwrap_or_else(|| {
                    panic!(
                        "{}",
                        bn_catalog::text("llvm", "msg.validated_member_field_reference")
                    )
                }),
            )
            .unwrap_or_else(|| {
                panic!(
                    "{}",
                    bn_catalog::text("llvm", "msg.validated_member_field_slot")
                )
            });
            let slot = format!("mbrsetptr{}", state.continuation_count);
            text.assign(
                &slot,
                I::gep(
                    T::I8,
                    O::reg(format!("v{}", object.0)),
                    vec![(T::I32, O::uint(u64::from(offset)))],
                ),
            );
            let value_ty = analysis.values.get(value).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("llvm", "msg.validated_value_type"))
            });
            if let (1, Some(field_ty)) = (indices.len(), field_ty.filter(is_region_place_field)) {
                let index = indices[0];
                let index_ty = analysis
                    .values
                    .get(&index)
                    .expect("validated indexed member index type");
                emit_region_place_set_index(
                    text,
                    module,
                    block_id,
                    &O::reg(&slot),
                    Some(&field_ty),
                    index,
                    index_ty,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    "region",
                    state,
                );
            } else {
                emit_vector_set_indices(
                    text,
                    module,
                    block_id,
                    O::reg(slot),
                    indices,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    analysis,
                    state,
                );
            }
        }
        Instruction::SetStaticIndex {
            target,
            indices,
            value,
            previous,
            ty,
            ..
        } => {
            let bn_ir::StaticRef { class, field } = &**target;
            let value_ty = analysis.values.get(value).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("llvm", "msg.validated_value_type"))
            });
            let static_ty = crate::analysis_validate::static_type(module, target)
                .filter(|static_ty| is_region_place_field(static_ty))
                .cloned();
            if let (1, Some(static_ty)) = (indices.len(), static_ty.as_ref()) {
                let index = indices[0];
                let index_ty = analysis
                    .values
                    .get(&index)
                    .expect("validated indexed static index type");
                emit_region_place_set_index(
                    text,
                    module,
                    block_id,
                    &O::global(static_global_name(class, field)),
                    Some(static_ty),
                    index,
                    index_ty,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    "region",
                    state,
                );
            } else {
                emit_vector_set_indices(
                    text,
                    module,
                    block_id,
                    O::global(static_global_name(class, field)),
                    indices,
                    *value,
                    value_ty,
                    ty,
                    *previous,
                    analysis,
                    state,
                );
            }
        }
        _ => return false,
    }
    true
}
