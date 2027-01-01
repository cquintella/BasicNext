#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T};
use crate::layout::vector_ty;

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_pointer_set_index(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    symbol_slot: usize,
    slot_ty: Option<&Type>,
    index: ValueId,
    index_ty: &Type,
    value: ValueId,
    value_ty: &Type,
    elem_ty: &Type,
    previous: Option<ValueId>,
    context: &'static str,
    state: &mut EmissionState,
) {
    let slot = O::reg(format!("s{symbol_slot}"));
    let place = vector_place(text, slot_ty, 1, elem_ty, slot.clone());
    // A pair taken out of an alternative is no longer one.
    let slot_ty = slot_ty.filter(|_| place == slot);
    emit_region_place_set_index(
        text, module, block_id, &place, slot_ty, index, index_ty, value, value_ty, elem_ty,
        previous, context, state,
    );
}

/// Stores through the pointer-region storage at `place`: a binding slot, a
/// class field or a `STATIC` field.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_region_place_set_index(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    place: &O,
    slot_ty: Option<&Type>,
    index: ValueId,
    index_ty: &Type,
    value: ValueId,
    value_ty: &Type,
    elem_ty: &Type,
    previous: Option<ValueId>,
    context: &'static str,
    state: &mut EmissionState,
) {
    let tag = state.continuation_count;
    let index_op = lower_index(text, index, index_ty);
    let value_op = coerce_to_type(text, module, value, value_ty, elem_ty);
    let ok = take_continuation(block_id, state);
    let llvm_elem = llvm_type(elem_ty).expect("validated indexed-store element");
    if let Some(member) =
        slot_ty.and_then(|slot| crate::layout::general_region_member(slot, elem_ty))
    {
        let raw = format!("setgen{tag}");
        text.assign(
            &raw,
            I::load(crate::general_alternative::layout(), place.clone()),
        );
        crate::general_alternative::extract_region(
            text,
            &format!("setfat{tag}"),
            &O::reg(raw),
            member,
        );
    } else {
        text.assign(format!("setfat{tag}"), I::load(vector_ty(), place.clone()));
    }
    emit_fat_pointer_store(
        text,
        module,
        elem_ty,
        block_id,
        context,
        tag,
        &O::reg(format!("setfat{tag}")),
        &index_op,
        &value_op,
        llvm_elem,
        previous,
        ok,
        state,
    );
}

/// Bounds-checks `index` against the vector `fat_pointer`: writes
/// `%{prefix}<ptr|len>{tag}` and traps through `continuation`.
#[allow(clippy::too_many_arguments)]
fn emit_bounds_check(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    prefix: &str,
    tag: usize,
    fat_pointer: &O,
    index: &LoweredIndex,
    continuation: String,
    context: &'static str,
) {
    let fat = fat_pointer.clone();
    text.assign(
        format!("{prefix}ptr{tag}"),
        I::extract(vector_ty(), fat.clone(), 0),
    );
    text.assign(format!("{prefix}len{tag}"), I::extract(vector_ty(), fat, 1));
    let length = O::reg(format!("{prefix}len{tag}"));
    if context == "region" {
        emit_null_region_check(text, block_id, state, &O::reg(format!("{prefix}ptr{tag}")));
    }
    emit_index_check(text, block_id, state, index, &length, continuation, context);
}

/// Writes `%{prefix}slot{tag}`, the element of type `llvm_elem` at `index`;
/// the element replaced goes to `previous` (explicit ownership).
#[allow(clippy::too_many_arguments)]
fn emit_element_store(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    elem_ty: &Type,
    prefix: &str,
    tag: usize,
    (index, value, llvm_elem): (&O, &O, crate::ir::LlvmType),
    previous: Option<ValueId>,
    state: &mut EmissionState,
) {
    let elem = llvm_elem;
    let slot = O::reg(format!("{prefix}slot{tag}"));
    let base = O::reg(format!("{prefix}ptr{tag}"));
    let at = vec![(T::I32, index.clone())];
    text.assign(format!("{prefix}slot{tag}"), I::gep(elem.clone(), base, at));
    if let Some(previous) = previous.filter(|_| {
        struct_owner(module, elem_ty).is_none() && !matches!(elem_ty, Type::Vector { .. })
    }) {
        text.assign(
            format!("v{}", previous.0),
            I::load(elem.clone(), slot.clone()),
        );
    }
    if matches!(elem_ty, Type::Vector { .. }) {
        let dest_row = format!("{prefix}destrow{tag}");
        let dest_ptr = format!("{prefix}destptr{tag}");
        let src_ptr = format!("{prefix}srcptr{tag}");
        text.assign(dest_row.clone(), I::load(vector_ty(), slot));
        if let Some(previous) = previous {
            // The store writes over the elements the IR releases after it.
            let row = O::reg(&dest_row);
            struct_elements::emit_keep_row(text, module, elem_ty, previous.0, &row);
        }
        text.assign(
            dest_ptr.clone(),
            I::extract(vector_ty(), O::reg(dest_row), 0),
        );
        text.assign(src_ptr.clone(), I::extract(vector_ty(), value.clone(), 0));
        vectors::emit_store_elements(text, module, elem_ty, O::reg(dest_ptr), O::reg(src_ptr));
    } else if let Some(owner) = struct_owner(module, elem_ty) {
        let dest = format!("{prefix}elemptr{tag}");
        text.assign(dest.clone(), I::load(T::Ptr, slot));
        members::emit_struct_replacement(
            text,
            module,
            &owner,
            O::reg(dest),
            value.clone(),
            previous,
            state,
        );
    } else {
        text.emit(I::store(elem, value.clone(), slot));
    }
}

/// Stores `value` through `indices` into the vector whose fat pointer is at
/// `place`: a binding, a field or a `STATIC`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_vector_set_indices(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    place: O,
    indices: &[ValueId],
    value: ValueId,
    value_ty: &Type,
    elem_ty: &Type,
    previous: Option<ValueId>,
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) {
    let base_tag = state.continuation_count;
    let value_op = coerce_to_type(text, module, value, value_ty, elem_ty);
    let llvm_elem = llvm_type(elem_ty).expect("validated indexed-store element");
    let first_row = format!("mdsetfat{base_tag}_0");
    let mut fat_pointer = O::reg(&first_row);
    text.assign(&first_row, I::load(vector_ty(), place));

    for (depth, index) in indices.iter().enumerate() {
        let tag = state.continuation_count;
        let index_ty = analysis
            .values
            .get(index)
            .expect("validated multidimensional index type");
        let index_op = lower_index(text, *index, index_ty);
        let continuation = take_continuation(block_id, state);
        emit_bounds_check(
            text,
            block_id,
            state,
            "mdset",
            tag,
            &fat_pointer,
            &index_op,
            continuation,
            "vector",
        );
        if depth + 1 == indices.len() {
            let store = (&index_op.at, &value_op, llvm_elem.clone());
            emit_element_store(text, module, elem_ty, "mdset", tag, store, previous, state);
        } else {
            let next = format!("mdsetfat{base_tag}_{}", depth + 1);
            let at = vec![(T::I32, index_op.at)];
            let row = I::gep(vector_ty(), O::reg(format!("mdsetptr{tag}")), at);
            text.assign(format!("mdsetslot{tag}"), row);
            text.assign(
                &next,
                I::load(vector_ty(), O::reg(format!("mdsetslot{tag}"))),
            );
            fat_pointer = O::reg(next);
        }
    }
    state.needs_numeric_overflow_trap = true;
}

#[allow(clippy::too_many_arguments)]
fn emit_fat_pointer_store(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    elem_ty: &Type,
    block_id: BlockId,
    context: &'static str,
    tag: usize,
    fat_pointer: &O,
    index: &LoweredIndex,
    value: &O,
    llvm_elem: crate::ir::LlvmType,
    previous: Option<ValueId>,
    continuation: String,
    state: &mut EmissionState,
) {
    emit_bounds_check(
        text,
        block_id,
        state,
        "set",
        tag,
        fat_pointer,
        index,
        continuation,
        context,
    );
    emit_element_store(
        text,
        module,
        elem_ty,
        "set",
        tag,
        (&index.at, value, llvm_elem),
        previous,
        state,
    );
    state.needs_numeric_overflow_trap = true;
}

/// Where an indexed store of `stored` through `count` indices finds the fat
/// pointer of a binding at `slot`. A binding of an alternative keeps the whole
/// alternative: when a member is a vector, the pair is taken out of it, with
/// length 0 unless the value holds a member that takes the store, so the
/// bounds check stops a store into the payload of another one.
pub(crate) fn vector_place(
    text: &mut crate::ir::LlvmModule,
    slot_ty: Option<&Type>,
    count: usize,
    stored: &Type,
    slot: O,
) -> O {
    let mut vectors = slot_ty
        .map(|ty| crate::layout::general_vector_members(ty, count, stored))
        .unwrap_or_default();
    let Some(first) = vectors.first().copied() else {
        return slot;
    };
    let region = slot_ty
        .filter(|_| count == 1)
        .and_then(|ty| crate::layout::general_region_member(ty, stored));
    vectors.extend(region);
    let name = format!("narrowed{}", text.fresh_tag());
    let reg = |suffix: &str| format!("{name}_{suffix}");
    let general = crate::general_alternative::layout();
    text.assign(reg("whole"), I::load(general.clone(), slot));
    let whole = O::reg(reg("whole"));
    crate::general_alternative::extract(text, &reg("held"), &whole, first);
    text.assign(reg("tag"), I::extract(general, whole, 0));
    let mut length = O::int(0);
    for (index, member) in vectors.into_iter().enumerate() {
        let is_member = reg(&format!("is{index}"));
        let chosen = reg(&format!("length{index}"));
        let tag = crate::general_alternative::tag(member);
        text.assign(
            &is_member,
            I::icmp(ICmpCond::Eq, T::I32, O::reg(reg("tag")), tag),
        );
        let held = O::reg(reg("held_veclen"));
        text.assign(&chosen, I::select(O::reg(is_member), T::I32, held, length));
        length = O::reg(chosen);
    }
    text.assign(
        reg("pair"),
        I::insert(vector_ty(), O::reg(reg("held")), T::I32, length, 1),
    );
    let place = reg("place");
    text.entry_alloca(&place, vector_ty());
    text.emit(I::store(vector_ty(), O::reg(reg("pair")), O::reg(&place)));
    O::reg(place)
}
