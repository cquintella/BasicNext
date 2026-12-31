// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Vectors with a dimension known only at run time: their defaults and their
// copies. Each instruction that makes one owns a heap buffer with the
// elements and, for two or more dimensions, one with the rows, freed when it
// runs again and when the function ends.
#![allow(clippy::wildcard_imports, clippy::too_many_arguments)]
use super::dynamic_shapes::{self, Dimensions, Extent};
use super::*;
use crate::ir::{CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};

/// How the elements of a dynamic vector lie in its buffer.
pub(crate) enum Shape {
    /// A table of pointers, then the bytes of each `STRUCT` of this owner.
    Structs(String),
    /// The elements, one after the other, of this many bytes each.
    Plain(u64),
}

impl Shape {
    pub(crate) fn of(module: &Module, ty: &Type) -> Self {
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

    /// The bytes of an element where its vector holds it.
    fn slot_bytes(&self) -> u64 {
        match self {
            Self::Structs(_) => struct_elements::POINTER_BYTES,
            Self::Plain(bytes) => *bytes,
        }
    }
}

pub(crate) fn lower_dynamic_default(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    destination: ValueId,
    ty: &Type,
    computed: &[ValueId],
    state: &mut EmissionState,
) {
    let Type::Vector { dimensions, .. } = ty else {
        return;
    };
    let dest = destination.0;
    let mut computed = computed.iter();
    let lengths = dimensions
        .iter()
        .enumerate()
        .map(|(level, dimension)| {
            if *dimension != bn_types::RUNTIME_DIMENSION {
                return O::uint(*dimension);
            }
            let id = computed.next().expect("validated computed dimensions");
            emit_length(
                text,
                analysis,
                block_id,
                &format!("{dest}_{level}"),
                *id,
                state,
            )
        })
        .collect();
    let dimensions = Dimensions::new(text, lengths);
    let extent = dimensions.extent(text);
    extent.emit_limits(text, block_id, dest, state);
    let shape = Shape::of(module, ty);
    let leaves = emit_buffer(
        text,
        module,
        block_id,
        dest,
        &shape,
        &extent.elements,
        state,
    );
    let start = emit_rows(
        text,
        block_id,
        dest,
        &dimensions,
        &extent,
        &shape,
        &leaves,
        state,
    );
    emit_defaults(
        text,
        module,
        dest,
        ty,
        &shape,
        &leaves,
        &extent.elements,
        state,
    );
    emit_result(text, dest, start, &dimensions);
}

/// Stops unless the vector `v{vector}` has the dimensions `declared`.
pub(crate) fn lower_check_dimensions(
    text: &mut crate::ir::LlvmModule,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    vector: ValueId,
    declared: &[ValueId],
    state: &mut EmissionState,
) {
    let lengths = declared
        .iter()
        .map(|id| {
            let tag = format!("check{}", text.fresh_tag());
            emit_length(text, analysis, block_id, &tag, *id, state)
        })
        .collect();
    let declared = Dimensions::new(text, lengths);
    let held = O::reg(format!("v{}", vector.0));
    let held = Dimensions::of(text, &held, declared.lengths.len());
    dynamic_shapes::emit_same(text, block_id, &declared, &held, state);
}

/// `v{destination}`: a copy of the vector value `source`, of type `ty`, in a
/// buffer of its own. The copy takes the references of the elements it receives.
pub(crate) fn lower_dynamic_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    destination: ValueId,
    source: &O,
    ty: &Type,
    state: &mut EmissionState,
) {
    let dest = destination.0;
    let shape = Shape::of(module, ty);
    let dimensions = Dimensions::of(text, source, dynamic_shapes::rank(ty));
    let extent = dimensions.extent(text);
    let count = &extent.elements;
    let leaves = emit_buffer(text, module, block_id, dest, &shape, count, state);
    let start = emit_rows(
        text,
        block_id,
        dest,
        &dimensions,
        &extent,
        &shape,
        &leaves,
        state,
    );
    let from = format!("dynveccopyfrom{dest}");
    text.assign(
        &from,
        I::extract(crate::layout::vector_ty(), source.clone(), 0),
    );
    let from = O::reg(from);
    match (&shape, dimensions.lengths.len()) {
        (Shape::Structs(owner), 1) => {
            struct_elements::emit_dynamic_copy(text, owner, dest, &leaves, from, count);
        }
        (Shape::Structs(owner), _) => {
            let (table, parts) =
                dimensions.gather_pointers(text, block_id, count, &[source], state);
            let from = parts[0].clone();
            struct_elements::emit_dynamic_copy(text, owner, dest, &leaves, from, count);
            crate::vectors::free(text, table);
        }
        (Shape::Plain(bytes), 1) => {
            dynamic_shapes::emit_move_elements(text, leaves, from, count, *bytes);
        }
        (Shape::Plain(bytes), _) => {
            dimensions.emit_nest(text, &start, &leaves, from, *bytes);
        }
    }
    emit_result(text, dest, start, &dimensions);
}

/// The rows of a vector of two or more dimensions, linked to its elements at
/// `leaves`; those of the last run of this instruction (a loop) are freed. The
/// result is where the vector starts.
fn emit_rows(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    dest: u32,
    dimensions: &Dimensions,
    extent: &Extent,
    shape: &Shape,
    leaves: &O,
    state: &mut EmissionState,
) -> O {
    if dimensions.lengths.len() < 2 {
        return leaves.clone();
    }
    let slot = O::reg(rows_slot(dest));
    let previous = format!("dynvecprevrows{dest}");
    text.assign(&previous, I::load(T::Ptr, slot.clone()));
    crate::vectors::free(text, O::reg(previous));
    text.emit(I::store(T::Ptr, O::null(), slot.clone()));
    let row = crate::vectors::emit_size(text, &crate::layout::vector_ty());
    let name = format!("dynvecrowtable{dest}");
    let rows = dynamic_shapes::emit_calloc(text, block_id, &name, extent.rows.clone(), row, state);
    text.emit(I::store(T::Ptr, rows.clone(), slot));
    dimensions.emit_nest(text, &rows, leaves, O::null(), shape.slot_bytes());
    rows
}

/// The slot with the row table that the instruction `dest` owns.
pub(crate) fn rows_slot(dest: u32) -> String {
    format!("dynvecrows{dest}")
}

/// The computed dimension `dim_id` as an `i64`, after the checks that stop the
/// program. `dest` makes its names unique.
fn emit_length(
    text: &mut crate::ir::LlvmModule,
    analysis: &LoweringAnalysis<'_>,
    block_id: BlockId,
    dest: &str,
    dim_id: ValueId,
    state: &mut EmissionState,
) -> O {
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

    let wide = wide_op.clone();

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
            Fact::Text(bn_diag::trap_texts::VECTOR_DIMENSION_NEGATIVE.into()),
        )],
    );

    // A dimension above the largest `INTEGER` traps before any allocation.
    let largest = i64::from(i32::MAX);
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

    let length = format!("dynveclen64_{dest}");
    text.assign(&length, I::cast(CastOp::Trunc, T::I128, wide, T::I64));
    O::reg(length)
}

/// Frees the buffer that the last run of this instruction left (a loop), and
/// reserves a zeroed one for `count` elements.
fn emit_buffer(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    dest: u32,
    shape: &Shape,
    count: &O,
    state: &mut EmissionState,
) -> O {
    let owned_slot = O::reg(format!("dynvecowned{dest}"));
    let len_slot = O::reg(format!("dynveclen{dest}"));
    let previous = format!("dynvecprev{dest}");
    text.assign(&previous, I::load(T::Ptr, owned_slot.clone()));
    let previous = O::reg(previous);
    if let Shape::Structs(owner) = shape {
        let length = format!("dynvecprevlen{dest}");
        text.assign(&length, I::load(T::I64, len_slot.clone()));
        let length = O::reg(length);
        struct_elements::emit_dynamic_free(text, owner, previous, length);
        text.emit(I::store(T::I64, O::int(0), len_slot.clone()));
    } else {
        crate::vectors::free(text, previous);
    }
    text.emit(I::store(T::Ptr, O::null(), owned_slot.clone()));

    let stride = match shape {
        Shape::Structs(owner) => O::uint(struct_elements::dynamic_element_stride(module, owner)),
        Shape::Plain(bytes) => O::uint(*bytes),
    };
    let name = format!("dynvecbuf{dest}");
    let buf_reg = dynamic_shapes::emit_calloc(text, block_id, &name, count.clone(), stride, state);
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
    if let Shape::Structs(owner) = shape {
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

/// `v{dest}`: the vector value that starts at `start`.
fn emit_result(text: &mut crate::ir::LlvmModule, dest: u32, start: O, dimensions: &Dimensions) {
    let length = format!("dynvecfatlen{dest}");
    let first = dimensions.lengths[0].clone();
    text.assign(&length, I::cast(CastOp::Trunc, T::I64, first, T::I32));
    crate::vectors::emit_fat(
        text,
        format!("dynvecfat0_{dest}"),
        format!("v{dest}"),
        start,
        O::reg(length),
    );
}
