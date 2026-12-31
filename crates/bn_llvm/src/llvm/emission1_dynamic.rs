// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Dynamic vector defaults: one runtime dimension, including the mixed shape
// whose outer dimension is runtime and whose nested dimensions are a fixed
// vector of STRUCTs.
#![allow(
    clippy::wildcard_imports,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};

pub(crate) fn lower_dynamic_default(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    destination: ValueId,
    ty: &Type,
    dynamic_dimensions: &[ValueId],
    state: &mut EmissionState,
) {
    let Type::Vector { element, .. } = ty else {
        unreachable!(
            "{}",
            bn_catalog::text("llvm", "msg.validated_dynamic_default_type")
        );
    };
    let mixed_row = struct_elements::mixed_row_type(module, ty);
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
                bn_catalog::text("llvm", "msg.vector_dimension_must_be_a_non_negative_size").into(),
            ),
        )],
    );

    // The element count, `LEN`, is an `INTEGER`: a dimension, or its product
    // with the row's, above the largest one traps before any allocation.
    let largest = largest_outer_dimension(ty);
    let is_too_large = I::icmp(ICmpCond::Sgt, T::I128, wide_op, O::int(largest));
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

    let struct_elem_owner = if mixed_row.is_some() {
        None
    } else {
        struct_owner(module, element)
    };
    let elem_bytes = if mixed_row.is_some() {
        0
    } else if let Some(owner) = &struct_elem_owner {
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
    if mixed_row.is_some() {
        let len_slot = O::reg(format!("dynveclen{dest}"));
        let prev_len = format!("dynvecprevlen{dest}");
        text.assign(&prev_len, I::load(T::I64, len_slot.clone()));
        struct_elements::emit_mixed_free(
            text,
            module,
            ty,
            &O::reg(prev_ptr),
            &O::reg(prev_len),
            state,
        );
        text.emit(I::store(T::I64, O::int(0), len_slot));
    } else if let Some(owner) = &struct_elem_owner {
        let len_slot = O::reg(format!("dynveclen{dest}"));
        let prev_len = format!("dynvecprevlen{dest}");
        text.assign(&prev_len, I::load(T::I64, len_slot.clone()));
        struct_elements::emit_dynamic_free(text, owner, O::reg(prev_ptr), O::reg(prev_len));
        text.emit(I::store(T::I64, O::int(0), len_slot));
    } else {
        text.emit(I::call(T::Void, "free", vec![(T::Ptr, O::reg(prev_ptr))]));
    }
    text.emit(I::store(T::Ptr, O::null(), owned_slot.clone()));

    // Allocate zero-initialized buffer on the heap via calloc.
    if let Some(row_ty) = &mixed_row {
        let row_elements = struct_elements::elements(module, row_ty).expect("mixed row elements");
        let row_storage = row_elements.storage();
        let row_size = crate::vectors::emit_size(text, &row_storage);
        let entry_size = crate::vectors::emit_size(text, &crate::layout::vector_ty());
        let stride = format!("dynvecstride{dest}");
        text.assign(
            &stride,
            I::binary(BinaryOp::Add, T::I64, row_size, entry_size),
        );
        // `calloc` refuses a product that does not fit; a `mul` here would wrap.
        text.assign(
            format!("dynvecbuf{dest}"),
            I::call(
                T::Ptr,
                "calloc",
                vec![(T::I64, len_i64.clone()), (T::I64, O::reg(&stride))],
            ),
        );
    } else {
        text.assign(
            format!("dynvecbuf{dest}"),
            I::call(
                T::Ptr,
                "calloc",
                vec![(T::I64, len_i64.clone()), (T::I64, O::uint(elem_bytes))],
            ),
        );
    }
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
    if mixed_row.is_some() {
        text.emit(I::store(
            T::I64,
            len_i64.clone(),
            O::reg(format!("dynveclen{dest}")),
        ));
        struct_elements::emit_mixed_default_rows(text, module, ty, &buf_reg, &len_i64, state);
    } else if let Some(owner) = &struct_elem_owner {
        text.emit(I::store(
            T::I64,
            len_i64.clone(),
            O::reg(format!("dynveclen{dest}")),
        ));
        struct_elements::emit_dynamic_default(text, module, owner, dest, &buf_reg, &len_i64, state);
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

/// The largest outer dimension whose vector still has an `INTEGER` element
/// count. A row with no elements leaves the outer dimension its own limit.
fn largest_outer_dimension(ty: &Type) -> i64 {
    let largest = i64::from(i32::MAX);
    let Type::Vector { dimensions, .. } = ty else {
        return largest;
    };
    dimensions[1..]
        .iter()
        .filter(|dimension| **dimension != bn_types::RUNTIME_DIMENSION)
        .try_fold(1_i64, |row, dimension| {
            row.checked_mul(i64::try_from(*dimension).ok()?)
        })
        .map_or(0, |row| if row == 0 { largest } else { largest / row })
}
