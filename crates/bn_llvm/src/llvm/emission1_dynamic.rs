// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Vectors whose first dimension is known only at run time, including the mixed
// shape whose nested dimensions are a fixed vector of STRUCTs: their defaults
// and their copies. Each instruction that makes one owns a heap buffer, freed
// when it runs again and when the function ends.
#![allow(clippy::wildcard_imports, clippy::too_many_arguments)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};

/// How the elements of a dynamic vector lie in its buffer.
enum Shape {
    /// A table of rows, then the storage of each row, a vector of `STRUCT`s.
    Rows(Type),
    /// A table of pointers, then the bytes of each `STRUCT` of this owner.
    Structs(String),
    /// The elements, one after the other, of this many bytes each.
    Plain(u64),
}

impl Shape {
    fn of(module: &Module, ty: &Type) -> Self {
        if let Some(row) = struct_elements::mixed_row_type(module, ty) {
            return Self::Rows(row);
        }
        let Type::Vector { element, .. } = ty else {
            unreachable!(
                "{}",
                bn_catalog::text("llvm", "msg.validated_dynamic_default_type")
            );
        };
        if let Some(owner) = struct_owner(module, element) {
            return Self::Structs(owner);
        }
        let (bytes, _) = llvm_storage_layout(module, element).unwrap_or_else(|| {
            panic!(
                "{}",
                bn_catalog::text("llvm", "msg.validated_vector_element_type")
            )
        });
        Self::Plain(u64::from(bytes))
    }
}

pub(crate) fn lower_dynamic_default(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    destination: ValueId,
    ty: &Type,
    dimension: ValueId,
    state: &mut EmissionState,
) {
    let dest = destination.0;
    let shape = Shape::of(module, ty);
    let (len_i32, len_i64) = emit_length(text, analysis, block_id, dest, ty, dimension, state);
    let buffer = emit_buffer(text, module, block_id, dest, ty, &shape, &len_i64, state);
    emit_defaults(text, module, dest, ty, &shape, &buffer, &len_i64, state);
    emit_result(text, dest, buffer, len_i32);
}

/// A copy of `source`, a vector of type `ty`, in a buffer of its own. The
/// copy takes the references of the elements it receives.
pub(crate) fn lower_dynamic_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    source: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) {
    let dest = destination.0;
    let shape = Shape::of(module, ty);
    let source = O::reg(format!("v{}", source.0));
    let [elements, length, wide] =
        ["from", "len32_", "len64_"].map(|part| format!("dynveccopy{part}{dest}"));
    text.assign(
        &elements,
        I::extract(crate::layout::vector_ty(), source.clone(), 0),
    );
    text.assign(&length, I::extract(crate::layout::vector_ty(), source, 1));
    text.assign(
        &wide,
        I::cast(CastOp::ZExt, T::I32, O::reg(&length), T::I64),
    );
    let (elements, count) = (O::reg(elements), O::reg(wide));
    let buffer = emit_buffer(text, module, block_id, dest, ty, &shape, &count, state);
    match &shape {
        Shape::Rows(_) => struct_elements::emit_mixed_rows(
            text,
            module,
            ty,
            &buffer,
            &count,
            Some(&elements),
            state,
        ),
        Shape::Structs(owner) => {
            struct_elements::emit_dynamic_copy(text, owner, dest, &buffer, elements, &count);
        }
        Shape::Plain(bytes) => {
            let size = format!("dynveccopybytes{dest}");
            text.assign(
                &size,
                I::binary(BinaryOp::Mul, T::I64, count, O::uint(*bytes)),
            );
            crate::vectors::emit_move_bytes(text, buffer.clone(), elements, O::reg(size));
        }
    }
    emit_result(text, dest, buffer, O::reg(length));
}

/// The outer dimension as the length of the vector and as a count of 64 bits,
/// after the checks that stop the program.
fn emit_length(
    text: &mut crate::ir::LlvmModule,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    dest: u32,
    ty: &Type,
    dim_id: ValueId,
    state: &mut EmissionState,
) -> (O, O) {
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
    (len_i32, len_i64)
}

/// Frees the buffer that the last run of this instruction left (a loop), and
/// reserves a zeroed one for `count` outer elements.
fn emit_buffer(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    dest: u32,
    ty: &Type,
    shape: &Shape,
    count: &O,
    state: &mut EmissionState,
) -> O {
    let owned_slot = O::reg(format!("dynvecowned{dest}"));
    let len_slot = O::reg(format!("dynveclen{dest}"));
    let previous = format!("dynvecprev{dest}");
    text.assign(&previous, I::load(T::Ptr, owned_slot.clone()));
    let previous = O::reg(previous);
    if matches!(shape, Shape::Plain(_)) {
        crate::vectors::free(text, previous);
    } else {
        let length = format!("dynvecprevlen{dest}");
        text.assign(&length, I::load(T::I64, len_slot.clone()));
        let length = O::reg(length);
        if let Shape::Structs(owner) = shape {
            struct_elements::emit_dynamic_free(text, owner, previous, length);
        } else {
            struct_elements::emit_mixed_free(text, module, ty, &previous, &length, state);
        }
        text.emit(I::store(T::I64, O::int(0), len_slot.clone()));
    }
    text.emit(I::store(T::Ptr, O::null(), owned_slot.clone()));

    let stride = match shape {
        Shape::Rows(row) => {
            let row = struct_elements::elements(module, row).expect("mixed row elements");
            let row_size = crate::vectors::emit_size(text, &row.storage());
            let entry_size = crate::vectors::emit_size(text, &crate::layout::vector_ty());
            let stride = format!("dynvecstride{dest}");
            text.assign(
                &stride,
                I::binary(BinaryOp::Add, T::I64, row_size, entry_size),
            );
            O::reg(stride)
        }
        Shape::Structs(owner) => O::uint(struct_elements::dynamic_element_stride(module, owner)),
        Shape::Plain(bytes) => O::uint(*bytes),
    };
    // `calloc` refuses a product that does not fit; a `mul` here would wrap.
    text.assign(
        format!("dynvecbuf{dest}"),
        I::call(
            T::Ptr,
            "calloc",
            vec![(T::I64, count.clone()), (T::I64, stride)],
        ),
    );
    let buf_reg = O::reg(format!("dynvecbuf{dest}"));
    let has_len = I::icmp(ICmpCond::Sgt, T::I64, count.clone(), O::int(0));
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
    if !matches!(shape, Shape::Plain(_)) {
        text.emit(I::store(T::I64, count.clone(), len_slot));
    }
    buf_reg
}

/// Gives each element its default. The zero bits of the buffer are the default
/// of every admitted element except a pointer (empty `STRING`, UTC `TIMEZONE`)
/// and a `STRUCT`, which runs its own default.
fn emit_defaults(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    dest: u32,
    ty: &Type,
    shape: &Shape,
    buf_reg: &O,
    len_i64: &O,
    state: &mut EmissionState,
) {
    let Type::Vector { element, .. } = ty else {
        return;
    };
    if matches!(shape, Shape::Rows(_)) {
        struct_elements::emit_mixed_rows(text, module, ty, buf_reg, len_i64, None, state);
    } else if let Shape::Structs(owner) = shape {
        struct_elements::emit_dynamic_default(text, module, owner, dest, buf_reg, len_i64, state);
    } else if crate::type_names::is_net_endpoint_type(element) {
        let tag = format!("dynvecdefendpoint{dest}");
        let value_name = format!("{tag}_value");
        crate::layout::emit_endpoint_default(text, &tag, &value_name);
        let value = O::reg(&value_name);
        super::counted_loop::emit_loop_to(text, state, &tag, len_i64, |text, _, at| {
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
        super::counted_loop::emit_loop_to(text, state, &tag, len_i64, |text, _, at| {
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
}

/// The vector value `{ buffer, length }`.
fn emit_result(text: &mut crate::ir::LlvmModule, dest: u32, buffer: O, length: O) {
    crate::vectors::emit_fat(
        text,
        format!("dynvecfat0_{dest}"),
        format!("v{dest}"),
        buffer,
        length,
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
