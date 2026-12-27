// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_ir::{Module, Type, ValueId};

use crate::arc_runtime::{struct_copy_storage_witness_name, struct_destroy_storage_witness_name};
use crate::general_alternative::{general_alternative, layout};
use crate::ir::{
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::layout::struct_owner;
use crate::return_storage::struct_storage_type;
use crate::vectors;

/// The STRUCT member of a supported alternative and its layout owner.
pub(crate) fn member<'a>(module: &Module, ty: &'a Type) -> Option<(&'a Type, String)> {
    let Type::Alternative(members) = ty else {
        return None;
    };
    // Imported STRUCT OR Error already uses a counted heap box in the status ABI.
    if crate::llvm_type(ty) != Some(T::Ptr) && general_alternative(ty).is_none() {
        return None;
    }
    members
        .iter()
        .find_map(|member| struct_owner(module, member).map(|owner| (member, owner)))
}

pub(crate) fn storage_owner(module: &Module, ty: &Type) -> Option<String> {
    struct_owner(module, ty).or_else(|| member(module, ty).map(|(_, owner)| owner))
}

/// The STRUCT address, or a null pointer when another member is active.
pub(crate) fn payload(text: &mut LlvmModule, ty: &Type, value: &O) -> O {
    if general_alternative(ty).is_none() {
        return value.clone();
    }
    let id = text.fresh_tag();
    let tag = O::reg(format!("struct_tag{id}"));
    let raw = O::reg(format!("struct_raw{id}"));
    let active = O::reg(format!("struct_is{id}"));
    let address = O::reg(format!("struct_address{id}"));
    text.assign(tag.to_string(), I::extract(layout(), value.clone(), 0));
    text.assign(raw.to_string(), I::extract(layout(), value.clone(), 1));
    let code = u64::from(bn_types::alternatives::OBJECT);
    text.assign(
        active.to_string(),
        I::icmp(ICmpCond::Eq, T::I32, tag, O::uint(code)),
    );
    text.assign(
        address.to_string(),
        I::select(active, T::Ptr, raw, O::null()),
    );
    address
}

/// Repoints the alternative when it holds the STRUCT. Other members keep their payload.
fn repoint(text: &mut LlvmModule, ty: &Type, value: O, address: O, target: O, out: &str) {
    let id = text.fresh_tag();
    let active = O::reg(format!("struct_present{id}"));
    text.assign(
        active.to_string(),
        I::icmp(ICmpCond::Ne, T::Ptr, address, O::null()),
    );
    if general_alternative(ty).is_some() {
        let raw = O::reg(format!("struct_other{id}"));
        let moved = O::reg(format!("struct_moved{id}"));
        text.assign(raw.to_string(), I::extract(layout(), value.clone(), 1));
        text.assign(moved.to_string(), I::select(active, T::Ptr, target, raw));
        text.assign(out, I::insert(layout(), value, T::Ptr, moved, 1));
    } else {
        text.assign(out, I::select(active, T::Ptr, target, O::null()));
    }
}

/// Writes the STRUCT member to fresh storage for a caller or parameter.
pub(crate) fn relocate(text: &mut LlvmModule, owner: &str, ty: &Type, value: O, storage: O) -> O {
    let source = payload(text, ty, &value);
    text.emit(copy_optional(owner, storage.clone(), source.clone()));
    let out = format!("struct_relocated{}", text.fresh_tag());
    repoint(text, ty, value, source, storage, &out);
    O::reg(out)
}

fn copy_name(owner: &str) -> String {
    format!(
        "__bn_copy_optional_struct_{}",
        crate::sanitize_symbol(owner)
    )
}

fn copy_optional(owner: &str, destination: O, source: O) -> I {
    I::call(
        T::Void,
        &copy_name(owner),
        vec![(T::Ptr, destination), (T::Ptr, source)],
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn replace(
    text: &mut LlvmModule,
    module: &Module,
    owner: &str,
    ty: &Type,
    destination: O,
    binding: O,
    value: O,
    previous: Option<ValueId>,
) -> O {
    let id = text.fresh_tag();
    let scratch = format!("struct_alt_stage{id}");
    let storage = struct_storage_type(module, owner);
    text.entry_alloca(&scratch, storage.clone());
    let source = payload(text, ty, &value);
    text.emit(copy_optional(owner, O::reg(&scratch), source.clone()));
    if let Some(previous) = previous {
        let snapshot = format!("struct_alt_previous{}", previous.0);
        text.entry_alloca(&snapshot, storage.clone());
        let old = format!("struct_alt_old{id}");
        let value_type = crate::llvm_type(ty).expect("validated alternative");
        text.assign(&old, I::load(value_type, binding));
        let old = O::reg(old);
        let address = payload(text, ty, &old);
        vectors::emit_move(text, &storage, O::reg(&snapshot), destination.clone());
        repoint(
            text,
            ty,
            old,
            address,
            O::reg(snapshot),
            &format!("v{}", previous.0),
        );
    } else {
        text.emit(I::call(
            T::Void,
            &struct_destroy_storage_witness_name(owner),
            vec![(T::Ptr, destination.clone())],
        ));
    }
    vectors::emit_move(text, &storage, destination.clone(), O::reg(scratch));
    let out = format!("struct_alternative{id}");
    repoint(text, ty, value, source, destination, &out);
    O::reg(out)
}

pub(crate) fn emit_witness(text: &mut LlvmModule, module: &Module, owner: &str) {
    let mut function = LlvmFunction::new_definition(
        copy_name(owner),
        T::Void,
        vec![(T::Ptr, "destination".into()), (T::Ptr, "source".into())],
    );
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let source = O::reg("source");
    let destination = O::reg("destination");
    text.assign(
        "absent",
        I::icmp(ICmpCond::Eq, T::Ptr, source.clone(), O::null()),
    );
    text.emit(I::cond_br(O::reg("absent"), "empty", "copy"));
    text.label("empty");
    vectors::emit_zero(
        text,
        &struct_storage_type(module, owner),
        destination.clone(),
    );
    text.emit(I::Ret { val: None });
    text.label("copy");
    text.emit(I::call(
        T::Void,
        &struct_copy_storage_witness_name(owner),
        vec![(T::Ptr, destination), (T::Ptr, source)],
    ));
    text.emit(I::Ret { val: None });
    text.end_function();
}

fn heap_witness_name(owner: &str, ty: &Type, clone: bool) -> String {
    let action = if clone { "clone" } else { "dispose" };
    let layout = if general_alternative(ty).is_some() {
        "tagged"
    } else {
        "nullable"
    };
    format!(
        "__bn_{action}_{layout}_struct_{}",
        crate::sanitize_symbol(owner)
    )
}

pub(crate) fn clone_field_call(owner: &str, ty: &Type, value: O) -> I {
    let value_type = crate::llvm_type(ty).expect("validated alternative");
    I::call(
        value_type.clone(),
        &heap_witness_name(owner, ty, true),
        vec![(value_type, value)],
    )
}

pub(crate) fn dispose_field_call(owner: &str, ty: &Type, value: O) -> I {
    let value_type = crate::llvm_type(ty).expect("validated alternative");
    I::call(
        T::Void,
        &heap_witness_name(owner, ty, false),
        vec![(value_type, value)],
    )
}

pub(crate) fn emit_field_witnesses(text: &mut LlvmModule, module: &Module) {
    let mut layouts = std::collections::BTreeMap::new();
    for class in module.field_layouts.keys() {
        for field in crate::layout::class_layout_fields(module, class) {
            if let Some((_, owner)) = member(module, &field.ty) {
                layouts
                    .entry((owner, general_alternative(&field.ty).is_some()))
                    .or_insert(field.ty);
            }
        }
    }
    for ((owner, _), ty) in layouts {
        emit_clone_field(text, module, &owner, &ty);
        emit_dispose_field(text, &owner, &ty);
    }
}

fn emit_clone_field(text: &mut LlvmModule, module: &Module, owner: &str, ty: &Type) {
    let value_type = crate::llvm_type(ty).expect("validated alternative");
    let mut function = LlvmFunction::new_definition(
        heap_witness_name(owner, ty, true),
        value_type.clone(),
        vec![(value_type.clone(), "value".into())],
    );
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let value = O::reg("value");
    let source = payload(text, ty, &value);
    text.assign(
        "absent",
        I::icmp(ICmpCond::Eq, T::Ptr, source.clone(), O::null()),
    );
    text.emit(I::cond_br(O::reg("absent"), "kept", "copy"));
    text.label("kept");
    text.emit(I::Ret {
        val: Some((value_type.clone(), value.clone())),
    });
    text.label("copy");
    let bytes = crate::layout::class_instance_bytes(module, owner);
    text.assign(
        "heap",
        I::call(
            T::Ptr,
            crate::runtime_abi::ALLOC_CHECKED.name,
            vec![(T::I64, O::uint(bytes))],
        ),
    );
    let heap = O::reg("heap");
    text.emit(I::call(
        T::Void,
        &struct_copy_storage_witness_name(owner),
        vec![(T::Ptr, heap.clone()), (T::Ptr, source.clone())],
    ));
    repoint(text, ty, value, source, heap, "copied");
    text.emit(I::Ret {
        val: Some((value_type, O::reg("copied"))),
    });
    text.end_function();
}

fn emit_dispose_field(text: &mut LlvmModule, owner: &str, ty: &Type) {
    let value_type = crate::llvm_type(ty).expect("validated alternative");
    let mut function = LlvmFunction::new_definition(
        heap_witness_name(owner, ty, false),
        T::Void,
        vec![(value_type, "value".into())],
    );
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let source = payload(text, ty, &O::reg("value"));
    text.emit(I::call(
        T::Void,
        &struct_destroy_storage_witness_name(owner),
        vec![(T::Ptr, source.clone())],
    ));
    text.emit(I::call(T::Void, "free", vec![(T::Ptr, source)]));
    text.emit(I::Ret { val: None });
    text.end_function();
}
