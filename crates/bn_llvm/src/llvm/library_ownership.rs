// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Counted library handles declared in `.binding` descriptors. The IR emits
//! `Retain` and `Release`; this module calls the runtime table, never
//! `bn_rt_arc_retain`. Handle 0 is the empty binding and the error arm of
//! `T OR Error`.

use super::{Ownership, fresh};
use crate::ir::{
    CastOp, ExternalSignature, ICmpCond, InstSink as _, LlvmInst, LlvmOperand, LlvmType,
};
use bn_ir::{Module, ModuleId};
use bn_types::Type;

/// Boxes a raw library ARC handle `i64` into its unique 16-byte `[cls_ptr, core_id]`
/// header box via `bn_rt_arc_box_library` (returns null for handle 0).
pub(crate) fn emit_box_library_handle(
    text: &mut crate::ir::LlvmModule,
    class_name: &str,
    handle: LlvmOperand,
    dest_reg: impl Into<String>,
) {
    text.declare_external(ExternalSignature {
        name: crate::runtime_abi::ARC_BOX_LIBRARY.name.to_string(),
        ret: LlvmType::Ptr,
        params: vec![LlvmType::I64, LlvmType::Ptr],
        variadic: false,
    });
    let class_global =
        LlvmOperand::global(format!(".bn_cls_{}", crate::sanitize_symbol(class_name)));
    text.assign(
        dest_reg,
        LlvmInst::call(
            LlvmType::Ptr,
            crate::runtime_abi::ARC_BOX_LIBRARY.name,
            vec![(LlvmType::I64, handle), (LlvmType::Ptr, class_global)],
        ),
    );
}

/// Extracts the raw `i64` core handle id from a 16-byte `[cls_ptr, core_id]`
/// header box pointer via `@bn_arc_weak_id` (returns `0` for null).
pub(crate) fn emit_unbox_library_handle(
    text: &mut crate::ir::LlvmModule,
    ptr_operand: LlvmOperand,
    dest_reg: impl Into<String>,
) {
    text.assign(
        dest_reg,
        LlvmInst::call(
            LlvmType::I64,
            crate::arc_runtime::WEAK_ID,
            vec![(LlvmType::Ptr, ptr_operand)],
        ),
    );
}

/// Bytes of the refcount header preceding a heap-boxed `STRUCT` carried in a
/// `{ i1, ptr, i64 }` (`Struct OR Error`) alternative.
const STRUCT_BOX_HEADER_BYTES: u64 = 8;

enum HandleCounting {
    Arc,
}

/// Whether `ty` is a counted library handle, a struct holding one, or a
/// `Struct OR Error` status alternative carrying a boxed struct.
pub(super) fn holds_counted_library(module: &Module, ty: &Type) -> bool {
    if status_struct_member(module, ty).is_some() {
        return true;
    }
    match ty {
        Type::Alternative(members) => members
            .iter()
            .any(|member| holds_counted_library(module, member)),
        other => handle_counting(module, other).is_some() || is_handle_struct(module, other),
    }
}

/// The ownership walk of a value of any type (`arc_ops::emit_ownership`),
/// passed in so a record's fields are walked by the caller's own code.
pub(super) type OwnershipWalk = fn(
    &mut crate::ir::LlvmModule,
    &Module,
    Ownership,
    &Type,
    &LlvmOperand,
    &mut crate::EmissionState,
);

/// Applies `op` when `ty` is a counted handle or a `Struct OR Error` record.
/// An exact `Struct` falls through so the struct walk releases its fields
/// without freeing the slot (that slot is the function's own storage).
pub(super) fn emit_if_counted(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    op: Ownership,
    ty: &Type,
    operand: &LlvmOperand,
    state: &mut crate::EmissionState,
    walk_value: OwnershipWalk,
) -> bool {
    if crate::general_alternative::general_alternative(ty).is_some() {
        return false;
    }
    if let Some(HandleCounting::Arc) = handle_counting(module, ty) {
        emit_arc_handle(text, module, ty, op, operand, state, walk_value);
        return true;
    }
    if let Some(record) = status_struct_member(module, ty) {
        emit_struct_alternative(text, module, op, &record, operand, state, walk_value);
        return true;
    }
    false
}

/// Allocates a refcounted heap box `[i64 refcount = 1][struct bytes]` and copies
/// `source` into the payload via the struct's copy witness. Returns the payload
/// pointer (`base + STRUCT_BOX_HEADER_BYTES`), compatible with direct field
/// access and narrowed loads.
pub(crate) fn emit_boxed_struct_copy(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    owner: &str,
    source: &LlvmOperand,
    tag: &str,
) -> LlvmOperand {
    let bytes = crate::layout::class_instance_bytes(module, owner);
    let total = bytes.saturating_add(STRUCT_BOX_HEADER_BYTES);
    let base = format!("{tag}_base");
    let payload = format!("{tag}_payload");
    text.declare_external(ExternalSignature {
        name: crate::runtime_abi::BOXED_ALLOC.name.to_string(),
        ret: LlvmType::Ptr,
        params: vec![LlvmType::I64],
        variadic: false,
    });
    text.assign(
        &base,
        LlvmInst::call(
            LlvmType::Ptr,
            crate::runtime_abi::BOXED_ALLOC.name,
            vec![(LlvmType::I64, LlvmOperand::uint(total))],
        ),
    );
    text.assign(
        &payload,
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: LlvmOperand::reg(&base),
            indices: vec![(
                LlvmType::I64,
                LlvmOperand::int(
                    i64::try_from(STRUCT_BOX_HEADER_BYTES).expect("struct box header fits i64"),
                ),
            )],
        },
    );
    let copy_witness = crate::arc_runtime::struct_copy_storage_witness_name(owner);
    text.emit(LlvmInst::call(
        LlvmType::Void,
        &copy_witness,
        vec![
            (LlvmType::Ptr, LlvmOperand::reg(&payload)),
            (LlvmType::Ptr, source.clone()),
        ],
    ));
    LlvmOperand::reg(&payload)
}

pub(crate) fn module_and_name(ty: &Type) -> Option<(ModuleId, &str)> {
    match ty {
        Type::ImportedNamed {
            module: id, name, ..
        }
        | Type::ImportedTypeName {
            module: id, name, ..
        } => Some((ModuleId::from(*id), name.as_str())),
        Type::Named(qualified) | Type::TypeName(qualified) => {
            let (id_text, name) = qualified.strip_prefix('#')?.split_once('.')?;
            let id = id_text.parse::<u32>().ok()?;
            Some((ModuleId(id), name))
        }
        _ => None,
    }
}

/// Whether `ty` is directly a counted library handle (or `Task`), or an
/// alternative whose value member is one (`Handle OR NULL`, `Handle OR Error`).
pub(crate) fn is_counted_library_handle(module: &Module, ty: &Type) -> bool {
    handle_counting(module, ty).is_some()
}

/// How a counted handle (or the handle member of `T OR Error`) is counted.
fn handle_counting(module: &Module, ty: &Type) -> Option<HandleCounting> {
    match ty {
        Type::Alternative(members) => members
            .iter()
            .find_map(|member| handle_counting(module, member)),
        Type::Named(name) if name == "Task" => Some(HandleCounting::Arc),
        other => {
            let (module_id, name) = module_and_name(other)?;
            let table = module.library_bindings.get(&module_id)?;
            let bn_ir::binding::HandleBinding::Arc { .. } = table.handle(name)?;
            Some(HandleCounting::Arc)
        }
    }
}

fn is_handle_struct(module: &Module, ty: &Type) -> bool {
    let Some((module_id, name)) = module_and_name(ty) else {
        return false;
    };
    let owner = format!("#{}.{name}", module_id.0);
    crate::layout::is_struct_type(module, ty)
        && crate::layout::class_layout_fields(module, &owner)
            .iter()
            .any(|field| holds_counted_library(module, &field.ty))
}

/// The `STRUCT` member of a `{ i1, ptr, i64 }` `Struct OR Error` alternative.
fn status_struct_member(module: &Module, ty: &Type) -> Option<Type> {
    let Type::Alternative(members) = ty else {
        return None;
    };
    if crate::layout::llvm_type(ty) != Some(crate::layout::handle_result_ty()) {
        return None;
    }
    members
        .iter()
        .find(|member| crate::layout::is_struct_type(module, member))
        .cloned()
}

fn emit_arc_handle(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    op: Ownership,
    operand: &LlvmOperand,
    state: &mut crate::EmissionState,
    walk_value: OwnershipWalk,
) {
    let runtime = match op {
        Ownership::Retain => crate::runtime_abi::ARC_RETAIN,
        Ownership::Release => crate::runtime_abi::ARC_RELEASE,
    };
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: runtime.name.to_string(),
        ret: LlvmType::I32,
        params: vec![LlvmType::I64, LlvmType::I32, LlvmType::I32],
        variadic: false,
    });
    let tag = fresh(state, "libarc");
    let live_label = format!("{tag}live");
    let done_label = format!("{tag}done");
    let handle = if crate::layout::llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
        let union = crate::layout::handle_result_ty();
        let err_label = format!("{tag}errrec");
        let ok_label = format!("{tag}ok");
        text.assign(
            format!("{tag}err"),
            LlvmInst::extract(union.clone(), operand.clone(), 0),
        );
        text.assign(
            format!("{tag}errptr"),
            LlvmInst::extract(union.clone(), operand.clone(), 1),
        );
        text.assign(
            format!("{tag}handle"),
            LlvmInst::extract(union, operand.clone(), 2),
        );
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(format!("{tag}err")),
            true_dest: err_label.clone(),
            false_dest: ok_label.clone(),
        });
        state.control_flow.label(text, err_label);
        walk_value(
            text,
            module,
            op,
            &Type::String,
            &LlvmOperand::reg(format!("{tag}errptr")),
            state,
        );
        text.emit(LlvmInst::Br {
            dest: done_label.clone(),
        });
        state.control_flow.label(text, ok_label);
        LlvmOperand::reg(format!("{tag}handle"))
    } else if crate::type_names::boxed_library_handle_class(module, ty).is_some() {
        // A boxed `HOST.NativeHandle` carries its core id at `+8` (same header
        // as any BN `CLASS`); null means an empty/released binding.
        let non_null_label = format!("{tag}box");
        text.assign(
            format!("{tag}null"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                LlvmType::Ptr,
                operand.clone(),
                LlvmOperand::null(),
            ),
        );
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(format!("{tag}null")),
            true_dest: done_label.clone(),
            false_dest: non_null_label.clone(),
        });
        state.control_flow.label(text, non_null_label);
        text.assign(
            format!("{tag}idptr"),
            LlvmInst::GetElementPtr {
                inbounds: false,
                elem_ty: LlvmType::I8,
                ptr: operand.clone(),
                indices: vec![(
                    LlvmType::I64,
                    LlvmOperand::int(crate::arc_runtime::ID_OFFSET),
                )],
            },
        );
        text.assign(
            format!("{tag}handle"),
            LlvmInst::load(LlvmType::I64, LlvmOperand::reg(format!("{tag}idptr"))),
        );
        LlvmOperand::reg(format!("{tag}handle"))
    } else {
        text.assign(
            format!("{tag}handle"),
            LlvmInst::cast(
                CastOp::PtrToInt,
                LlvmType::Ptr,
                operand.clone(),
                LlvmType::I64,
            ),
        );
        LlvmOperand::reg(format!("{tag}handle"))
    };
    text.assign(
        format!("{tag}zero"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::I64,
            handle.clone(),
            LlvmOperand::int(0),
        ),
    );
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}zero")),
        true_dest: done_label.clone(),
        false_dest: live_label.clone(),
    });
    state.control_flow.label(text, live_label);
    if op == Ownership::Release && state.defers_releases {
        crate::deferred_release::defer_handle(
            text,
            crate::deferred_release::Step::Library,
            &handle,
            state,
        );
        text.emit(LlvmInst::Br {
            dest: done_label.clone(),
        });
        state.control_flow.label(text, done_label);
        return;
    }
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: crate::runtime_abi::TRAP_REPORT_FAILURE.name.to_string(),
        ret: LlvmType::Void,
        params: vec![LlvmType::Ptr],
        variadic: false,
    });
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: crate::runtime_abi::EXIT.name.to_string(),
        ret: LlvmType::Void,
        params: vec![LlvmType::I32],
        variadic: false,
    });
    let line = LlvmOperand::int(i64::try_from(state.span.start().line).unwrap_or(0));
    let column = LlvmOperand::int(i64::try_from(state.span.start().column).unwrap_or(0));
    let fail_label = format!("{tag}fail");
    text.assign(
        format!("{tag}rc"),
        LlvmInst::call(
            LlvmType::I32,
            runtime.name,
            vec![
                (LlvmType::I64, handle),
                (LlvmType::I32, line),
                (LlvmType::I32, column),
            ],
        ),
    );
    text.assign(
        format!("{tag}bad"),
        LlvmInst::icmp(
            ICmpCond::Slt,
            LlvmType::I32,
            LlvmOperand::reg(format!("{tag}rc")),
            LlvmOperand::int(0),
        ),
    );
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}bad")),
        true_dest: fail_label.clone(),
        false_dest: done_label.clone(),
    });
    state.control_flow.label(text, fail_label);
    text.emit(LlvmInst::call(
        LlvmType::Void,
        crate::runtime_abi::TRAP_REPORT_FAILURE.name,
        vec![(LlvmType::Ptr, LlvmOperand::null())],
    ));
    text.emit(LlvmInst::call(
        LlvmType::Void,
        crate::runtime_abi::EXIT.name,
        vec![(LlvmType::I32, LlvmOperand::int(1))],
    ));
    text.emit(LlvmInst::Unreachable);
    state.control_flow.label(text, done_label);
}

/// Retains or releases the heap-boxed `STRUCT` carried in field 1 of a
/// `{ i1, ptr, i64 }` (`Struct OR Error`) value.
///
/// The error arm holds an `ErrorRecord`, never a struct box, so it skips the
/// struct box completely. A null pointer (taken slot) does nothing. On retain
/// the box's 8-byte header count increments; on release it decrements, and only
/// the last release (`count == 0`) walks the struct's fields and frees the
/// allocation base (`rec - STRUCT_BOX_HEADER_BYTES`).
fn emit_struct_alternative(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    op: Ownership,
    record: &Type,
    operand: &LlvmOperand,
    state: &mut crate::EmissionState,
    walk_value: OwnershipWalk,
) {
    let tag = fresh(state, "sbox");
    let union = crate::layout::handle_result_ty();
    let done = format!("{tag}done");
    let check_ptr = format!("{tag}ptr");
    let update = format!("{tag}upd");
    let header_offset =
        -i64::try_from(STRUCT_BOX_HEADER_BYTES).expect("struct box header fits i64");

    let err_rec = format!("{tag}errrec");
    text.assign(
        format!("{tag}err"),
        LlvmInst::extract(union.clone(), operand.clone(), 0),
    );
    text.assign(
        format!("{tag}rec"),
        LlvmInst::extract(union, operand.clone(), 1),
    );
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}err")),
        true_dest: err_rec.clone(),
        false_dest: check_ptr.clone(),
    });
    state.control_flow.label(text, err_rec);
    walk_value(
        text,
        module,
        op,
        &Type::String,
        &LlvmOperand::reg(format!("{tag}rec")),
        state,
    );
    text.emit(LlvmInst::Br { dest: done.clone() });
    state.control_flow.label(text, check_ptr);
    text.assign(
        format!("{tag}null"),
        LlvmInst::icmp(
            ICmpCond::Eq,
            LlvmType::Ptr,
            LlvmOperand::reg(format!("{tag}rec")),
            LlvmOperand::null(),
        ),
    );
    text.emit(LlvmInst::CondBr {
        cond: LlvmOperand::reg(format!("{tag}null")),
        true_dest: done.clone(),
        false_dest: update.clone(),
    });
    state.control_flow.label(text, update);
    text.assign(
        format!("{tag}base"),
        LlvmInst::GetElementPtr {
            inbounds: false,
            elem_ty: LlvmType::I8,
            ptr: LlvmOperand::reg(format!("{tag}rec")),
            indices: vec![(LlvmType::I64, LlvmOperand::int(header_offset))],
        },
    );
    text.declare_external(ExternalSignature {
        name: crate::runtime_abi::TRAP_REPORT_FAILURE.name.to_string(),
        ret: LlvmType::Void,
        params: vec![LlvmType::Ptr],
        variadic: false,
    });
    text.declare_external(ExternalSignature {
        name: crate::runtime_abi::EXIT.name.to_string(),
        ret: LlvmType::Void,
        params: vec![LlvmType::I32],
        variadic: false,
    });
    let fail = format!("{tag}fail");
    match op {
        Ownership::Retain => {
            text.declare_external(ExternalSignature {
                name: crate::runtime_abi::BOXED_RETAIN.name.to_string(),
                ret: LlvmType::I32,
                params: vec![LlvmType::Ptr],
                variadic: false,
            });
            text.assign(
                format!("{tag}rc"),
                LlvmInst::call(
                    LlvmType::I32,
                    crate::runtime_abi::BOXED_RETAIN.name,
                    vec![(LlvmType::Ptr, LlvmOperand::reg(format!("{tag}base")))],
                ),
            );
            text.assign(
                format!("{tag}bad"),
                LlvmInst::icmp(
                    ICmpCond::Slt,
                    LlvmType::I32,
                    LlvmOperand::reg(format!("{tag}rc")),
                    LlvmOperand::int(0),
                ),
            );
            text.emit(LlvmInst::CondBr {
                cond: LlvmOperand::reg(format!("{tag}bad")),
                true_dest: fail.clone(),
                false_dest: done.clone(),
            });
            state.control_flow.label(text, fail);
            text.emit(LlvmInst::call(
                LlvmType::Void,
                crate::runtime_abi::TRAP_REPORT_FAILURE.name,
                vec![(LlvmType::Ptr, LlvmOperand::null())],
            ));
            text.emit(LlvmInst::call(
                LlvmType::Void,
                crate::runtime_abi::EXIT.name,
                vec![(LlvmType::I32, LlvmOperand::int(1))],
            ));
            text.emit(LlvmInst::Unreachable);
        }
        Ownership::Release => {
            text.declare_external(ExternalSignature {
                name: crate::runtime_abi::BOXED_RELEASE.name.to_string(),
                ret: LlvmType::I32,
                params: vec![LlvmType::Ptr],
                variadic: false,
            });
            let check_destroy = format!("{tag}checkdestroy");
            let destroy = format!("{tag}destroy");
            text.assign(
                format!("{tag}rc"),
                LlvmInst::call(
                    LlvmType::I32,
                    crate::runtime_abi::BOXED_RELEASE.name,
                    vec![(LlvmType::Ptr, LlvmOperand::reg(format!("{tag}base")))],
                ),
            );
            text.assign(
                format!("{tag}bad"),
                LlvmInst::icmp(
                    ICmpCond::Slt,
                    LlvmType::I32,
                    LlvmOperand::reg(format!("{tag}rc")),
                    LlvmOperand::int(0),
                ),
            );
            text.emit(LlvmInst::CondBr {
                cond: LlvmOperand::reg(format!("{tag}bad")),
                true_dest: fail.clone(),
                false_dest: check_destroy.clone(),
            });
            state.control_flow.label(text, fail);
            text.emit(LlvmInst::call(
                LlvmType::Void,
                crate::runtime_abi::TRAP_REPORT_FAILURE.name,
                vec![(LlvmType::Ptr, LlvmOperand::null())],
            ));
            text.emit(LlvmInst::call(
                LlvmType::Void,
                crate::runtime_abi::EXIT.name,
                vec![(LlvmType::I32, LlvmOperand::int(1))],
            ));
            text.emit(LlvmInst::Unreachable);
            state.control_flow.label(text, check_destroy);
            text.assign(
                format!("{tag}zero"),
                LlvmInst::icmp(
                    ICmpCond::Eq,
                    LlvmType::I32,
                    LlvmOperand::reg(format!("{tag}rc")),
                    LlvmOperand::int(1),
                ),
            );
            text.emit(LlvmInst::CondBr {
                cond: LlvmOperand::reg(format!("{tag}zero")),
                true_dest: destroy.clone(),
                false_dest: done.clone(),
            });
            state.control_flow.label(text, destroy);
            walk_value(
                text,
                module,
                Ownership::Release,
                record,
                &LlvmOperand::reg(format!("{tag}rec")),
                state,
            );
            if let Some(owner) = crate::layout::struct_owner(module, record) {
                let destroy_storage =
                    crate::arc_runtime::struct_destroy_storage_witness_name(&owner);
                text.emit(LlvmInst::call(
                    LlvmType::Void,
                    &destroy_storage,
                    vec![(LlvmType::Ptr, LlvmOperand::reg(format!("{tag}rec")))],
                ));
            }
            text.emit(LlvmInst::call(
                LlvmType::Void,
                "free",
                vec![(LlvmType::Ptr, LlvmOperand::reg(format!("{tag}base")))],
            ));
            text.emit(LlvmInst::Br { dest: done.clone() });
        }
    }
    state.control_flow.label(text, done);
}

#[cfg(test)]
#[path = "library_ownership_tests.rs"]
mod tests;
