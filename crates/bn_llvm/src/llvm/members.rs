// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Members of objects and `STRUCT`s: reads, stores and their replacement.
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_arguments
)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use crate::layout::vector_ty;
use crate::names::value_reg as v;
use crate::vectors::*;

pub(crate) fn emit_store_object_class(
    text: &mut crate::ir::LlvmModule,
    object: ValueId,
    class_global: &str,
) {
    text.emit(I::store(T::Ptr, O::global(class_global), v(object)));
}

/// Stores `value` into the field at `field_offset` of `object`. Under
/// Deep-copies a vector value into `dest_ptr`, releasing the previous buffer held in `dest_ptr`.
pub(crate) fn emit_vector_field_store(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    dest_ptr: O,
    source_val: O,
    field_ty: &Type,
    defer_previous_free: bool,
    state: &mut EmissionState,
) {
    let tag = state.continuation_count;
    state.continuation_count += 1;
    let structs = struct_elements::elements(module, field_ty);
    if let Some((storage, _)) = struct_elements::storage_of(module, field_ty)
        .filter(|_| structs.is_some() || nest(field_ty).is_some())
    {
        let size_ptr = format!("vcopy_nsizeptr_{tag}");
        text.assign(
            &size_ptr,
            I::gep(storage, O::null(), vec![(T::I32, O::int(1))]),
        );
        text.assign(
            format!("vcopy_bytes_{tag}"),
            I::cast(CastOp::PtrToInt, T::Ptr, O::reg(&size_ptr), T::I64),
        );
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: crate::runtime_abi::ALLOC_CHECKED.name.to_string(),
            ret: T::Ptr,
            params: vec![T::I64],
            variadic: false,
        });
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: "bn_rt_vector_nest".to_string(),
            ret: T::Void,
            params: vec![T::Ptr, T::Ptr, T::Ptr, T::Ptr, T::I32, T::I64],
            variadic: false,
        });
        text.assign(
            format!("vcopy_buf_{tag}"),
            I::call(
                T::Ptr,
                crate::runtime_abi::ALLOC_CHECKED.name,
                vec![(T::I64, O::reg(format!("vcopy_bytes_{tag}")))],
            ),
        );
        text.assign(
            format!("vcopy_src_{tag}"),
            I::extract(vector_ty(), source_val.clone(), 0),
        );
        text.assign(
            format!("vcopy_len_{tag}"),
            I::extract(vector_ty(), source_val, 1),
        );
        let buffer = O::reg(format!("vcopy_buf_{tag}"));
        let source = O::reg(format!("vcopy_src_{tag}"));
        if let Some(structs) = &structs {
            structs.emit_new(text, &buffer);
        }
        emit_copy_elements(text, module, field_ty, buffer, source);
        text.assign(
            format!("vcopy_old_{tag}"),
            I::load(vector_ty(), dest_ptr.clone()),
        );
        let old = I::extract(vector_ty(), O::reg(format!("vcopy_old_{tag}")), 0);
        text.assign(format!("vcopy_oldptr_{tag}"), old);
        if !defer_previous_free {
            free_vector(
                text,
                module,
                field_ty,
                &format!("vcopy_old_{tag}"),
                O::reg(format!("vcopy_oldptr_{tag}")),
            );
        }
        emit_fat(
            text,
            format!("vcopy_fat0_{tag}"),
            format!("vcopy_fat_{tag}"),
            O::reg(format!("vcopy_buf_{tag}")),
            O::reg(format!("vcopy_len_{tag}")),
        );
        text.emit(I::store(
            vector_ty(),
            O::reg(format!("vcopy_fat_{tag}")),
            dest_ptr,
        ));
        return;
    }
    let Type::Vector { element, .. } = field_ty else {
        unreachable!(
            "{}",
            bn_catalog::text("llvm", "msg.vector_field_store_on_non_vector_type")
        )
    };
    let element_llvm = llvm_type(element).expect("validated vector field element");
    let fat = source_val;
    text.assign(
        format!("vcopy_src_{tag}"),
        I::extract(vector_ty(), fat.clone(), 0),
    );
    text.assign(format!("vcopy_len_{tag}"), I::extract(vector_ty(), fat, 1));
    let wide = I::cast(
        CastOp::ZExt,
        T::I32,
        O::reg(format!("vcopy_len_{tag}")),
        T::I64,
    );
    text.assign(format!("vcopy_len64_{tag}"), wide);
    let element_bytes: u64 = match element_llvm {
        T::I1 | T::I8 => 1,
        T::I16 => 2,
        T::I32 | T::Float => 4,
        T::I64 | T::Double | T::Ptr => 8,
        _ => unreachable!("validated scalar vector field element"),
    };
    let bytes = I::binary(
        BinaryOp::Mul,
        T::I64,
        O::reg(format!("vcopy_len64_{tag}")),
        O::uint(element_bytes),
    );
    text.assign(format!("vcopy_bytes_{tag}"), bytes);
    let copy = I::call(
        T::Ptr,
        "malloc",
        vec![(T::I64, O::reg(format!("vcopy_bytes_{tag}")))],
    );
    text.assign(format!("vcopy_buf_{tag}"), copy);
    memcpy(
        text,
        O::reg(format!("vcopy_buf_{tag}")),
        O::reg(format!("vcopy_src_{tag}")),
        O::reg(format!("vcopy_bytes_{tag}")),
    );
    text.assign(
        format!("vcopy_old_{tag}"),
        I::load(vector_ty(), dest_ptr.clone()),
    );
    let old = I::extract(vector_ty(), O::reg(format!("vcopy_old_{tag}")), 0);
    text.assign(format!("vcopy_oldptr_{tag}"), old);
    if !defer_previous_free {
        free(text, O::reg(format!("vcopy_oldptr_{tag}")));
    }
    emit_fat(
        text,
        format!("vcopy_fat0_{tag}"),
        format!("vcopy_fat_{tag}"),
        O::reg(format!("vcopy_buf_{tag}")),
        O::reg(format!("vcopy_len_{tag}")),
    );
    text.emit(I::store(
        vector_ty(),
        O::reg(format!("vcopy_fat_{tag}")),
        dest_ptr,
    ));
}

/// Stages a STRUCT replacement before transferring the old storage to the IR.
pub(crate) fn emit_struct_replacement(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    owner: &str,
    destination: O,
    source: O,
    previous: Option<ValueId>,
    state: &mut EmissionState,
) {
    let bytes = class_instance_bytes(module, owner);
    let size = usize::try_from(bytes).expect("validated STRUCT size fits usize");
    let tag = state.continuation_count;
    state.continuation_count += 1;
    let staging = format!("structreplace{tag}");
    text.entry_alloca(&staging, T::Array(size, Box::new(T::I8)));
    let copy = arc_runtime::struct_copy_storage_witness_name(owner);
    text.emit(I::call(
        T::Void,
        &copy,
        vec![(T::Ptr, O::reg(&staging)), (T::Ptr, source)],
    ));
    if let Some(previous) = previous {
        let snapshot = format!("v{}", previous.0);
        text.entry_alloca(&snapshot, T::Array(size, Box::new(T::I8)));
        text.emit(I::call(
            T::Void,
            crate::runtime_abi::memmove().name,
            vec![
                (T::Ptr, O::reg(snapshot)),
                (T::Ptr, destination.clone()),
                (T::I64, O::uint(bytes)),
                (T::I1, O::bool(false)),
            ],
        ));
    } else {
        let dispose = arc_runtime::struct_destroy_storage_witness_name(owner);
        text.emit(I::call(
            T::Void,
            &dispose,
            vec![(T::Ptr, destination.clone())],
        ));
    }
    text.emit(I::call(
        T::Void,
        crate::runtime_abi::memmove().name,
        vec![
            (T::Ptr, destination),
            (T::Ptr, O::reg(staging)),
            (T::I64, O::uint(bytes)),
            (T::I1, O::bool(false)),
        ],
    ));
}

/// Stores a value in a member, returning its previous content when requested.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_set_member(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    object: ValueId,
    field_offset: u32,
    value: ValueId,
    value_ty: &Type,
    field_ty: &Type,
    previous: Option<ValueId>,
    weak: bool,
    state: &mut EmissionState,
) {
    let llvm_ty = llvm_type(field_ty).expect("validated member type");
    let mut value_op = coerce_to_type(text, module, value, value_ty, field_ty);
    let member_name = crate::fresh(state, "setmbrptr");
    let member = O::reg(&member_name);
    let offset = vec![(T::I32, O::uint(u64::from(field_offset)))];
    text.assign(member_name, I::gep(T::I8, v(object), offset));
    if let Some(owner) = struct_owner(module, field_ty) {
        emit_struct_replacement(text, module, &owner, member, value_op, previous, state);
        return;
    }
    if let Some(previous) = previous {
        text.assign(
            format!("v{}", previous.0),
            I::load(llvm_ty.clone(), member.clone()),
        );
    }
    if crate::alternative_vectors::has_field_storage(module, field_ty) {
        crate::alternative_vectors::store(
            text,
            module,
            member,
            value_op,
            field_ty,
            previous.is_some(),
        );
        return;
    }
    if matches!(field_ty, Type::Vector { .. }) {
        let defer = previous.is_some();
        emit_vector_field_store(text, module, member, value_op, field_ty, defer, state);
        return;
    }
    if weak {
        value_op = arc_ops::weak_store_operand(text, &value_op, state);
    }
    text.emit(I::store(llvm_ty, value_op, member));
}

pub(crate) fn emit_member(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    object: ValueId,
    field_offset: u32,
    field_ty: &Type,
    weak: bool,
    state: &mut EmissionState,
) {
    let llvm_ty = llvm_type(field_ty).expect("validated member type");
    let dest = destination.0;
    let null = I::icmp(ICmpCond::Eq, T::Ptr, v(object), O::null());
    text.assign(format!("membernull{dest}"), null);
    let live = take_continuation(block_id, state);
    emit_trap(
        text,
        block_id,
        state,
        &O::reg(format!("membernull{dest}")),
        live,
        bn_diag::DiagId::USE_AFTER_RELEASE,
        vec![("detail", Fact::Text("binding was released".into()))],
    );
    let member = O::reg(format!("mbrptr{dest}"));
    let offset = vec![(T::I32, O::uint(u64::from(field_offset)))];
    text.assign(format!("mbrptr{dest}"), I::gep(T::I8, v(object), offset));
    if weak {
        // A weak field stores the core id (see `weak_ref::weak_read`).
        text.assign(format!("weakfield{dest}"), I::load(T::Ptr, member));
        crate::weak_ref::weak_read(
            text,
            &format!("v{dest}"),
            &O::reg(format!("weakfield{dest}")),
        );
    } else if is_struct_type(module, field_ty) {
        text.assign(
            format!("v{dest}"),
            I::gep(T::I8, member, vec![(T::I32, O::int(0))]),
        );
    } else {
        text.assign(format!("v{dest}"), I::load(llvm_ty, member));
    }
}
