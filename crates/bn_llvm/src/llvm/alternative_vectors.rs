// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Storage of fixed vector members in alternative-typed fields. These fields
//! own their vector buffers, while a loaded value borrows the buffer.

use bn_ir::{Module, Type};
use bn_types::alternatives::member_code;

use crate::general_alternative::{general_alternative, layout};
use crate::ir::{
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::{struct_elements, vectors};

pub(crate) fn members(ty: &Type) -> impl Iterator<Item = &Type> {
    general_alternative(ty)
        .into_iter()
        .flatten()
        .filter(|member| vectors::fixed_vector_array(member).is_some())
}

pub(crate) fn has_member(ty: &Type) -> bool {
    members(ty).next().is_some()
}

/// Each vector member has a separate buffer, including its own row links.
pub(crate) fn frame_layout(module: &Module, ty: &Type) -> T {
    T::Struct(
        members(ty)
            .map(|ty| {
                struct_elements::storage_of(module, ty)
                    .expect("fixed vector storage")
                    .0
            })
            .collect(),
    )
}

fn member_buffer(text: &mut LlvmModule, storage: &T, base: &O, index: usize) -> String {
    let name = format!("alt_member{}", text.fresh_tag());
    text.assign(
        &name,
        I::gep(
            storage.clone(),
            base.clone(),
            vec![(T::I32, O::int(0)), (T::I32, O::uint(index as u64))],
        ),
    );
    name
}

pub(crate) fn initialize(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    base: &O,
    mut state: Option<&mut crate::EmissionState>,
) {
    let storage = frame_layout(module, ty);
    for (index, vector) in members(ty).enumerate() {
        let buffer = member_buffer(text, &storage, base, index);
        struct_elements::emit_new(text, module, vector, &O::reg(&buffer));
        if let Some(state) = state.as_deref_mut() {
            struct_elements::track_frame_storage(module, &buffer, vector, state);
        }
    }
}

pub(crate) fn reserve(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    name: &str,
    state: &mut crate::EmissionState,
) {
    text.entry_alloca(name, frame_layout(module, ty));
    initialize(text, module, ty, &O::reg(name), Some(state));
}

/// Copies a vector into its member buffer and leaves all other payloads alone.
pub(crate) fn relocate(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    value: &O,
    base: &O,
    out: &str,
) {
    let buffers = frame_layout(module, ty);
    let tag = format!("alt_tag{}", text.fresh_tag());
    let raw = format!("alt_raw{}", text.fresh_tag());
    text.assign(&tag, I::extract(layout(), value.clone(), 0));
    text.assign(&raw, I::extract(layout(), value.clone(), 1));
    let mut pointer = O::reg(&raw);
    for (index, vector) in members(ty).enumerate() {
        let code = member_code(vector).expect("validated vector member");
        let buffer = O::reg(member_buffer(text, &buffers, base, index));
        let active = format!("alt_match{}", text.fresh_tag());
        let readable = format!("alt_read{}", text.fresh_tag());
        let new = format!("alt_moved{}", text.fresh_tag());
        text.assign(
            &active,
            I::icmp(ICmpCond::Eq, T::I32, O::reg(&tag), O::uint(u64::from(code))),
        );
        text.assign(
            &readable,
            I::select(O::reg(&active), T::Ptr, O::reg(&raw), buffer.clone()),
        );
        vectors::emit_copy_elements(text, module, vector, buffer.clone(), O::reg(readable));
        text.assign(&new, I::select(O::reg(&active), T::Ptr, buffer, pointer));
        pointer = O::reg(new);
    }
    text.assign(out, I::insert(layout(), value.clone(), T::Ptr, pointer, 1));
}

fn suffix(ty: &Type) -> String {
    use std::fmt::Write as _;
    let mut suffix = String::new();
    for member in members(ty) {
        let Type::Vector { dimensions, .. } = member else {
            continue;
        };
        let tag = member_code(member).expect("validated vector member");
        write!(&mut suffix, "_m{tag}").expect("write to String");
        for dimension in dimensions {
            match dimension.fixed() {
                Some(length) => write!(&mut suffix, "_{length}").expect("write to String"),
                None => suffix.push_str("_n"),
            }
        }
    }
    suffix
}

fn copy_name(ty: &Type) -> String {
    format!("__bn_copy_alternative_vector{}", suffix(ty))
}

fn free_name(ty: &Type) -> String {
    format!("__bn_free_alternative_vector{}", suffix(ty))
}

pub(crate) fn copy_call(ty: &Type, value: O) -> I {
    I::call(layout(), &copy_name(ty), vec![(layout(), value)])
}

pub(crate) fn free_call(ty: &Type, value: O) -> I {
    I::call(T::Void, &free_name(ty), vec![(layout(), value)])
}

pub(crate) fn store(
    text: &mut LlvmModule,
    module: &Module,
    field: O,
    value: O,
    ty: &Type,
    defer_free: bool,
) {
    let tag = text.fresh_tag();
    let value_type = crate::llvm_type(ty).expect("validated alternative field");
    let value = clone_field(module, ty, value, &tag.to_string(), |name, instruction| {
        text.assign(name, instruction);
    });
    if !defer_free {
        let old = format!("alt_field_old{tag}");
        text.assign(&old, I::load(value_type.clone(), field.clone()));
        for free in field_frees(module, ty, &O::reg(old)) {
            text.emit(free);
        }
    }
    text.emit(I::store(value_type, value, field));
}

pub(crate) fn has_field_storage(module: &Module, ty: &Type) -> bool {
    has_member(ty) || crate::alternative_structs::member(module, ty).is_some()
}

/// Clones the active aggregate payload for a field without counting its references.
pub(crate) fn clone_field(
    module: &Module,
    ty: &Type,
    mut value: O,
    tag: &str,
    mut assign: impl FnMut(&str, I),
) -> O {
    if has_member(ty) {
        let copied = format!("alt_field_vector_{tag}");
        assign(&copied, copy_call(ty, value));
        value = O::reg(copied);
    }
    if let Some((_, owner)) = crate::alternative_structs::member(module, ty) {
        let copied = format!("alt_field_struct_{tag}");
        assign(
            &copied,
            crate::alternative_structs::clone_field_call(&owner, ty, value),
        );
        value = O::reg(copied);
    }
    value
}

pub(crate) fn field_frees(module: &Module, ty: &Type, value: &O) -> impl Iterator<Item = I> {
    has_member(ty)
        .then(|| free_call(ty, value.clone()))
        .into_iter()
        .chain(
            crate::alternative_structs::member(module, ty).map(|(_, owner)| {
                crate::alternative_structs::dispose_field_call(&owner, ty, value.clone())
            }),
        )
}

pub(crate) fn emit_witnesses(text: &mut LlvmModule, module: &Module) {
    let mut types = std::collections::BTreeMap::new();
    for owner in module.field_layouts.keys() {
        for field in crate::layout::class_layout_fields(module, owner) {
            if has_member(&field.ty) {
                types.entry(suffix(&field.ty)).or_insert(field.ty);
            }
        }
    }
    if !types.is_empty() {
        crate::ir::write_declarations(
            text,
            &[
                &crate::runtime_abi::ALLOC_CHECKED,
                &crate::runtime_abi::FREE,
            ],
        );
        crate::ir::write_declarations(text, &[&crate::runtime_abi::memmove()]);
    }
    for ty in types.values() {
        emit_witness(text, module, ty, true);
        emit_witness(text, module, ty, false);
    }
}

fn emit_witness(text: &mut LlvmModule, module: &Module, ty: &Type, copy: bool) {
    let (name, result) = if copy {
        (copy_name(ty), layout())
    } else {
        (free_name(ty), T::Void)
    };
    let mut function =
        LlvmFunction::new_definition(name, result.clone(), vec![(layout(), "value".into())]);
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let value = O::reg("value");
    text.assign("tag", I::extract(layout(), value.clone(), 0));
    text.assign("buffer", I::extract(layout(), value.clone(), 1));
    for (index, vector) in members(ty).enumerate() {
        let active = format!("active{index}");
        let code = member_code(vector).expect("validated vector member");
        text.assign(
            &active,
            I::icmp(
                ICmpCond::Eq,
                T::I32,
                O::reg("tag"),
                O::uint(u64::from(code)),
            ),
        );
        let handle = format!("handle{index}");
        let next = format!("next{index}");
        text.emit(I::cond_br(O::reg(active), &handle, &next));
        text.label(&handle);
        if copy {
            let (storage, _) =
                struct_elements::storage_of(module, vector).expect("fixed vector storage");
            let slot = O::reg(format!("copy{index}"));
            let bytes = vectors::emit_size(text, &storage);
            text.assign(
                format!("copy{index}"),
                I::call(
                    T::Ptr,
                    crate::runtime_abi::ALLOC_CHECKED.name,
                    vec![(T::I64, bytes)],
                ),
            );
            struct_elements::emit_new(text, module, vector, &slot);
            vectors::emit_copy_elements(text, module, vector, slot.clone(), O::reg("buffer"));
            let copied = format!("copied{index}");
            text.assign(&copied, I::insert(layout(), value.clone(), T::Ptr, slot, 1));
            text.emit(I::Ret {
                val: Some((result.clone(), O::reg(copied))),
            });
        } else {
            vectors::free_vector(
                text,
                module,
                vector,
                &format!("alt{index}"),
                O::reg("buffer"),
            );
            text.emit(I::Ret { val: None });
        }
        text.label(&next);
    }
    text.emit(I::Ret {
        val: copy.then_some((result, value)),
    });
    text.end_function();
}
