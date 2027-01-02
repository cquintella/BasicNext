// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Vectors: indexing with bounds checks, storage, copies and release
// (literals: vector_literals.rs; `IS` tests: is_emission.rs).
#![allow(
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_arguments
)]
use super::*;
use crate::ir::{BinaryOp, CastOp, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::{AlternativeLayout, handle_result_ty, vector_ty};
#[path = "nested_vectors.rs"]
mod nested_vectors;
pub(crate) use nested_vectors::{
    NEST_ELEMENTS_FIELD, Nest, emit_vector_length, literal_length, nest,
};
#[path = "is_emission.rs"]
mod is_emission;
pub(crate) use is_emission::emit_is;

/// The register of a value (`%v<id>`).
use crate::names::value_reg as v;

const MEMSET: &str = "llvm.memset.p0.i64";

pub(crate) fn free(text: &mut crate::ir::LlvmModule, pointer: O) {
    text.emit(I::call(T::Void, "free", vec![(T::Ptr, pointer)]));
}

pub(crate) fn memcpy(text: &mut crate::ir::LlvmModule, target: O, source: O, bytes: O) {
    let args = vec![
        (T::Ptr, target),
        (T::Ptr, source),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, "llvm.memcpy.p0.p0.i64", args));
}

/// `%{name}0 = { ptr, i32 }` holding `pointer`, then `%{name}` with `length`
/// (`name0` is spelled `{name}0` or `{name}0_` per caller).
pub(crate) fn emit_fat(
    text: &mut crate::ir::LlvmModule,
    first: String,
    name: String,
    pointer: O,
    length: O,
) {
    let fat = vector_ty();
    text.assign(
        &first,
        I::insert(fat.clone(), O::undef(), T::Ptr, pointer, 0),
    );
    text.assign(name, I::insert(fat, O::reg(first), T::I32, length, 1));
}

/// Frees the heap buffer that a vector field held before it was replaced.
pub(crate) fn emit_free_vector_buffer(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: ValueId,
    ty: &Type,
) {
    let n = value.0;
    text.assign(format!("delptr{n}"), I::extract(vector_ty(), v(value), 0));
    free_vector(
        text,
        module,
        ty,
        &format!("del{n}"),
        O::reg(format!("delptr{n}")),
    );
}

/// Frees `buffer`, the heap storage of a vector of type `ty`, with the vectors
/// inside its elements. `tag` names the registers and must be fresh.
pub(crate) fn free_vector(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    tag: &str,
    buffer: O,
) {
    let (registers, call) = free_steps(module, ty, tag, buffer);
    for (register, value) in registers {
        text.assign(register, value);
    }
    text.emit(call);
}

/// The instructions of [`free_vector`]: the registers to assign and the call.
pub(crate) fn free_steps(
    module: &Module,
    ty: &Type,
    tag: &str,
    buffer: O,
) -> (Vec<(String, I)>, I) {
    match struct_elements::elements(module, ty) {
        Some(elements) => elements.free(tag, buffer),
        None => (Vec::new(), I::call(T::Void, "free", vec![(T::Ptr, buffer)])),
    }
}

pub(crate) fn emit_vector_index(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    object: O,
    index: ValueId,
    index_ty: &Type,
    ty: &Type,
    context: &'static str,
    state: &mut EmissionState,
) {
    let elem_ty = llvm_type(ty).expect("validated index element");
    let dest = destination.0;
    let r = |name: &str| O::reg(format!("vec{name}{dest}"));
    let ok = take_continuation(block_id, state);
    let index = lower_index(text, index, index_ty);
    text.assign(
        format!("vecptr{dest}"),
        I::extract(vector_ty(), object.clone(), 0),
    );
    text.assign(format!("veclen{dest}"), I::extract(vector_ty(), object, 1));
    if context == "region" {
        emit_null_region_check(text, block_id, state, &r("ptr"));
    }
    emit_index_check(text, block_id, state, &index, &r("len"), ok, context);
    let slot = I::gep(elem_ty.clone(), r("ptr"), vec![(T::I32, index.at)]);
    text.assign(format!("vecslot{dest}"), slot);
    text.assign(format!("v{dest}"), I::load(elem_ty, r("slot")));
    state.needs_numeric_overflow_trap = true;
}

pub(crate) fn emit_optional_float_default(text: &mut crate::ir::LlvmModule, destination: ValueId) {
    let dest = destination.0;
    let optional = T::struct_of([T::I1, T::Double]);
    let flag = I::insert(optional.clone(), O::undef(), T::I1, O::bool(false), 0);
    text.assign(format!("na{dest}"), flag);
    let na = O::reg(format!("na{dest}"));
    let value = I::insert(optional, na, T::Double, O::float(0.0), 1);
    text.assign(format!("v{dest}"), value);
}

pub(crate) fn extract_optional_float(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    value: ValueId,
) {
    let optional = T::struct_of([T::I1, T::Double]);
    text.assign(
        format!("v{}", destination.0),
        I::extract(optional, v(value), 1),
    );
}

/// Whether a dimension of the vector `ty` is known only when the program runs.
pub(crate) fn is_dynamic_vector(ty: &Type) -> bool {
    matches!(ty, Type::Vector { dimensions, .. } if bn_types::has_runtime_dimension(dimensions))
}

/// The storage of a fixed vector and its outermost count: `[count x element]`
/// for one dimension, the block of [`nested_vectors`] for more.
pub(crate) fn fixed_vector_array(ty: &Type) -> Option<(T, u64)> {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        return None;
    };
    let [count] = dimensions.as_slice() else {
        return nest(ty).map(|nest| (nest.storage(), nest.count()));
    };
    let count = count.fixed()?;
    let length = usize::try_from(count).ok()?;
    Some((T::Array(length, Box::new(llvm_type(element)?)), count))
}

/// Copies the elements of the fixed vector `ty` from `source` to the
/// storage `target`.
pub(crate) fn emit_copy_elements(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    target: O,
    source: O,
) {
    if let Some(elements) = struct_elements::elements(module, ty) {
        elements.emit_copy(text, &target, source);
        return;
    }
    if let Some(nest) = nest(ty) {
        nest.emit_copy(text, &target, source);
        return;
    }
    let Some((array, _)) = fixed_vector_array(ty) else {
        return;
    };
    emit_move(text, &array, target, source);
}

/// Copies the elements of the vector that starts at `source` over those of the
/// element at `target` of a vector of more dimensions: its rows stay.
pub(crate) fn emit_store_elements(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    target: O,
    source: O,
) {
    match (nest(ty), struct_elements::elements(module, ty)) {
        (Some(nest), Some(elements)) => elements.emit_store(text, &nest, target, source),
        (Some(nest), None) => nest.emit_store(text, target, source),
        (None, _) => emit_copy_elements(text, module, ty, target, source),
    }
}

/// The size of one `block`, which the target decides.
pub(crate) fn emit_size(text: &mut crate::ir::LlvmModule, block: &T) -> O {
    let tag = text.fresh_tag();
    let size = I::gep(block.clone(), O::null(), vec![(T::I32, O::int(1))]);
    text.assign(format!("vsize{tag}"), size);
    let size = O::reg(format!("vsize{tag}"));
    text.assign(
        format!("vbytes{tag}"),
        I::cast(CastOp::PtrToInt, T::Ptr, size, T::I64),
    );
    O::reg(format!("vbytes{tag}"))
}

/// Moves the bytes of one `block`.
pub(crate) fn emit_move(text: &mut crate::ir::LlvmModule, block: &T, target: O, source: O) {
    let bytes = emit_size(text, block);
    emit_move_bytes(text, target, source, bytes);
}

pub(crate) fn emit_move_bytes(text: &mut crate::ir::LlvmModule, target: O, source: O, bytes: O) {
    let args = vec![
        (T::Ptr, target),
        (T::Ptr, source),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, crate::runtime_abi::memmove().name, args));
}

/// Zeroes the bytes of the `block` at `target`. A type of the program decides
/// how large a block is, and LLVM takes minutes over a `store` of a large one.
pub(crate) fn emit_zero(text: &mut crate::ir::LlvmModule, block: &T, target: O) {
    let bytes = emit_size(text, block);
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: MEMSET.to_owned(),
        ret: T::Void,
        params: vec![T::Ptr, T::I8, T::I64, T::I1],
        variadic: false,
    });
    let args = vec![
        (T::Ptr, target),
        (T::I8, O::int(0)),
        (T::I64, bytes),
        (T::I1, O::bool(false)),
    ];
    text.emit(I::call(T::Void, MEMSET, args));
}

/// The elements a vector slot owns: a fixed vector is a value (`0.7.md`,
/// "value / copy semantics"), so a slot never points at another binding's
/// elements. `vprev` keeps a replaced content alive for its release when
/// the elements hold references.
pub(crate) fn emit_vector_storage(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    slot: usize,
    ty: &Type,
    references: bool,
    state: &mut EmissionState,
) {
    let (name, kept) = (format!("vstore{slot}"), format!("vprev{slot}"));
    if crate::alternative_vectors::has_member(ty) {
        crate::alternative_vectors::reserve(text, module, ty, &name, state);
        if references {
            crate::alternative_vectors::reserve(text, module, ty, &kept, state);
        }
        text.emit(I::store(
            general_alternative::layout(),
            O::zero_initializer(),
            O::reg(format!("s{slot}")),
        ));
        return;
    }
    let Some((array, count)) = fixed_vector_array(ty) else {
        return;
    };
    let storage = O::reg(&name);
    if struct_elements::reserve(text, module, &name, ty, state) {
        if references {
            struct_elements::reserve(text, module, &kept, ty, state);
        }
    } else {
        text.entry_alloca(name, array.clone());
        struct_elements::emit_new(text, module, ty, &storage);
        if references {
            text.entry_alloca(kept, array);
        }
    }
    emit_fat(
        text,
        format!("vinit{slot}"),
        format!("vinitlen{slot}"),
        storage,
        O::uint(count),
    );
    let fat = O::reg(format!("vinitlen{slot}"));
    text.emit(I::store(vector_ty(), fat, O::reg(format!("s{slot}"))));
}

/// Before a store replaces a vector whose elements hold references: moves
/// the old elements from `storage` to `previous` and points `binding` there,
/// so the `previous` load the IR releases reads the old content.
pub(crate) fn emit_vector_keep_previous(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    (storage, previous, binding): (&O, &O, &O),
    ty: &Type,
) {
    if crate::alternative_vectors::has_member(ty) {
        let tag = text.fresh_tag();
        let layout = general_alternative::layout();
        let old = format!("vpold{tag}");
        text.assign(&old, I::load(layout.clone(), binding.clone()));
        let moved = format!("vpfat{tag}");
        emit_vector_relocate(text, module, &O::reg(old), ty, previous, &moved);
        text.emit(I::store(layout, O::reg(moved), binding.clone()));
        return;
    }
    if fixed_vector_array(ty).is_some() {
        emit_copy_elements(text, module, ty, previous.clone(), storage.clone());
        let tag = text.fresh_tag();
        text.assign(format!("vpold{tag}"), I::load(vector_ty(), binding.clone()));
        let old = O::reg(format!("vpold{tag}"));
        let moved = I::insert(vector_ty(), old, T::Ptr, previous.clone(), 0);
        text.assign(format!("vpfat{tag}"), moved);
        let fat = O::reg(format!("vpfat{tag}"));
        text.emit(I::store(vector_ty(), fat, binding.clone()));
    }
}

/// Copies a vector or the active vector member of an alternative into its binding.
pub(crate) fn emit_binding_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    storage: &O,
    value: &O,
    ty: &Type,
) -> Option<O> {
    if !matches!(ty, Type::Alternative(_)) {
        return emit_vector_copy(text, module, storage, value, ty);
    }
    let out = format!("vcbinding{}", text.fresh_tag());
    emit_vector_relocate(text, module, value, ty, storage, &out)?;
    Some(O::reg(out))
}

/// Copies the elements of `value` (a `{ ptr, i32 }`) into `storage`; the
/// result points there.
pub(crate) fn emit_vector_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    storage: &crate::ir::LlvmOperand,
    value: &crate::ir::LlvmOperand,
    ty: &Type,
) -> Option<crate::ir::LlvmOperand> {
    fixed_vector_array(ty)?;
    let tag = text.fresh_tag();
    text.assign(
        format!("vcsrc{tag}"),
        I::extract(vector_ty(), value.clone(), 0),
    );
    let source = O::reg(format!("vcsrc{tag}"));
    emit_copy_elements(text, module, ty, storage.clone(), source);
    let moved = I::insert(vector_ty(), value.clone(), T::Ptr, storage.clone(), 0);
    text.assign(format!("vcfat{tag}"), moved);
    Some(O::reg(format!("vcfat{tag}")))
}

/// Whether a `Default` of `ty` with `dimensions` is a fixed vector of two or
/// more dimensions with scalar or reference elements.
pub(crate) fn nested_default(ty: &Type, dimensions: &[usize], dynamic: &[ValueId]) -> bool {
    dynamic.is_empty() && nest(ty).is_some_and(|nest| nest.has_default(dimensions))
}

/// Whether a value of `ty` carries a vector of two or more dimensions, whose
/// copies call `bn_rt_vector_nest`.
pub(crate) fn carries_nested_vector(ty: &Type) -> bool {
    nest(ty).is_some()
        || crate::alternative_vectors::members(ty).any(|vector| nest(vector).is_some())
}

/// Whether a vector payload needs fixed storage.
pub(crate) fn has_fixed_storage(ty: &Type) -> bool {
    fixed_vector_array(ty).is_some() || crate::alternative_vectors::has_member(ty)
}

/// Moves a returned vector (of `ty`) out of storage about to die into
/// `buffer`, as register `out`: never a pointer into the callee's frame. A
/// general alternative moves only when it holds its vector member; the
/// `select` keeps the copy's source readable otherwise.
pub(crate) fn emit_vector_relocate(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    value: &O,
    ty: &Type,
    buffer: &O,
    out: &str,
) -> Option<()> {
    if crate::alternative_vectors::has_member(ty) {
        crate::alternative_vectors::relocate(text, module, ty, value, buffer, out);
        return Some(());
    }
    let moved = emit_vector_copy(text, module, buffer, value, ty)?;
    let fat = I::insert(vector_ty(), moved, T::Ptr, buffer.clone(), 0);
    text.assign(out, fat);
    Some(())
}
