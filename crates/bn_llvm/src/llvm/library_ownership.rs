// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Counted library handles declared in `.binding` descriptors. The IR emits
//! `Retain` and `Release`; this module calls the runtime table, never
//! `bn_rt_arc_retain`. Handle 0 is the empty binding and the error arm of
//! `T OR Error`.

use super::{Ownership, emit_ownership, fresh};
use crate::ir::{CastOp, ICmpCond, InstSink as _, LlvmInst, LlvmOperand, LlvmType};
use bn_ir::{Module, ModuleId};
use bn_types::Type;

enum HandleCounting<'a> {
    Arc,
    Hooks {
        retain: &'a str,
        release: &'a str,
        context: bool,
    },
}

/// Whether `ty` is a counted library handle, a struct holding one, or an
/// alternative that holds one.
pub(super) fn holds_counted_library(module: &Module, ty: &Type) -> bool {
    match ty {
        Type::Alternative(members) => members
            .iter()
            .any(|member| holds_counted_library(module, member)),
        other => handle_counting(module, other).is_some() || is_handle_struct(module, other),
    }
}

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
) -> bool {
    match handle_counting(module, ty) {
        Some(HandleCounting::Arc) => {
            emit_arc_handle(text, ty, op, operand, state);
            return true;
        }
        Some(HandleCounting::Hooks {
            retain,
            release,
            context,
        }) => {
            let symbol = match op {
                Ownership::Retain => retain,
                Ownership::Release => release,
            };
            emit_handle(text, ty, operand, symbol, context, state);
            return true;
        }
        None => {}
    }
    if let Some(record) = handle_struct_member(module, ty) {
        emit_struct_alternative(text, module, op, &record, operand, state);
        return true;
    }
    false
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

/// How a counted handle (or the handle member of `T OR Error`) is counted.
fn handle_counting<'a>(module: &'a Module, ty: &Type) -> Option<HandleCounting<'a>> {
    match ty {
        Type::Alternative(members) => members
            .iter()
            .find_map(|member| handle_counting(module, member)),
        other => {
            let (module_id, name) = module_and_name(other)?;
            let table = module.library_bindings.get(&module_id)?;
            match table.handle(name)? {
                bn_ir::binding::HandleBinding::Arc { .. } => Some(HandleCounting::Arc),
                bn_ir::binding::HandleBinding::Hooks { retain, release } => {
                    Some(HandleCounting::Hooks {
                        retain: retain.as_str(),
                        release: release.as_str(),
                        context: table.abi == Some(0),
                    })
                }
            }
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

/// The handle-bearing `STRUCT` member of a `Struct OR Error` alternative.
fn handle_struct_member(module: &Module, ty: &Type) -> Option<Type> {
    let Type::Alternative(members) = ty else {
        return None;
    };
    members
        .iter()
        .find(|member| is_handle_struct(module, member))
        .cloned()
}

fn extract_handle_i64(
    text: &mut crate::ir::LlvmModule,
    ty: &Type,
    operand: &LlvmOperand,
    tag: &str,
) -> LlvmOperand {
    if crate::layout::llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
        let union = crate::layout::handle_result_ty();
        text.assign(
            format!("{tag}err"),
            LlvmInst::extract(union.clone(), operand.clone(), 0),
        );
        text.assign(
            format!("{tag}raw"),
            LlvmInst::extract(union, operand.clone(), 2),
        );
        text.assign(
            format!("{tag}handle"),
            LlvmInst::select(
                LlvmOperand::reg(format!("{tag}err")),
                LlvmType::I64,
                LlvmOperand::int(0),
                LlvmOperand::reg(format!("{tag}raw")),
            ),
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
    }
}

fn emit_arc_handle(
    text: &mut crate::ir::LlvmModule,
    ty: &Type,
    op: Ownership,
    operand: &LlvmOperand,
    state: &mut crate::EmissionState,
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
    let handle = extract_handle_i64(text, ty, operand, &tag);
    let live_label = format!("{tag}live");
    let done_label = format!("{tag}done");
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
    let line = LlvmOperand::int(i64::try_from(state.span.start.line).unwrap_or(0));
    let column = LlvmOperand::int(i64::try_from(state.span.start.column).unwrap_or(0));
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
    text.emit(LlvmInst::Br {
        dest: done_label.clone(),
    });
    state.control_flow.label(text, done_label);
}

fn emit_handle(
    text: &mut crate::ir::LlvmModule,
    ty: &Type,
    operand: &LlvmOperand,
    symbol: &str,
    context: bool,
    state: &mut crate::EmissionState,
) {
    let mut params = Vec::new();
    let mut args = Vec::new();
    if context {
        let reg = fresh(state, "libctx");
        let (pointer, value) = crate::native_call::emit_program_context(text, &reg);
        params.push(pointer.clone());
        args.push((pointer, value));
    }
    params.push(LlvmType::I64);
    text.declare_external(crate::ir::abi::ExternalSignature {
        name: symbol.to_string(),
        ret: LlvmType::I32,
        params,
        variadic: false,
    });
    let tag = fresh(state, "libown");
    let handle = extract_handle_i64(text, ty, operand, &tag);
    args.push((LlvmType::I64, handle));
    text.assign(
        format!("{tag}rc"),
        LlvmInst::call(LlvmType::I32, symbol, args),
    );
}

/// Releases or retains the keys in a `KeyPair OR Error` and, on release,
/// frees the record the constructor allocated. An error still frees that
/// record; it holds no keys. A null pointer (the binding was already taken)
/// does nothing.
fn emit_struct_alternative(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    op: Ownership,
    record: &Type,
    operand: &LlvmOperand,
    state: &mut crate::EmissionState,
) {
    let tag = fresh(state, "kprec");
    let union = crate::layout::handle_result_ty();
    let done = format!("{tag}done");
    let check_ptr = format!("{tag}ptr");
    let walk = format!("{tag}walk");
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
        true_dest: format!("{tag}free"),
        false_dest: check_ptr.clone(),
    });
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
        false_dest: walk.clone(),
    });
    state.control_flow.label(text, walk);
    emit_ownership(
        text,
        module,
        op,
        record,
        &LlvmOperand::reg(format!("{tag}rec")),
        state,
    );
    text.emit(LlvmInst::Br {
        dest: format!("{tag}free"),
    });
    state.control_flow.label(text, format!("{tag}free"));
    if op == Ownership::Release {
        text.assign(
            format!("{tag}free_null"),
            LlvmInst::icmp(
                ICmpCond::Eq,
                LlvmType::Ptr,
                LlvmOperand::reg(format!("{tag}rec")),
                LlvmOperand::null(),
            ),
        );
        text.emit(LlvmInst::CondBr {
            cond: LlvmOperand::reg(format!("{tag}free_null")),
            true_dest: done.clone(),
            false_dest: format!("{tag}do_free"),
        });
        state.control_flow.label(text, format!("{tag}do_free"));
        text.emit(LlvmInst::call(
            LlvmType::Void,
            "free",
            vec![(LlvmType::Ptr, LlvmOperand::reg(format!("{tag}rec")))],
        ));
    }
    text.emit(LlvmInst::Br { dest: done.clone() });
    state.control_flow.label(text, done);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bn_ir::binding::{BindingTable, HandleBinding};
    use std::sync::Arc;

    fn sample_module() -> (Module, ModuleId) {
        let mut module = Module::default();
        let web_id = ModuleId(42);
        let mut table = BindingTable {
            version: 1,
            archive: "bn_web".to_string(),
            ..Default::default()
        };
        table.handles.insert(
            "Client".to_string(),
            HandleBinding::Hooks {
                retain: "bn_rt_web_client_retain".to_string(),
                release: "bn_rt_web_client_release".to_string(),
            },
        );
        module.library_bindings.insert(web_id, Arc::new(table));
        (module, web_id)
    }

    #[test]
    fn descriptor_handle_holds_counted_library() {
        let (module, web_id) = sample_module();
        let client_ty = Type::ImportedNamed {
            module: bn_types::ModuleId(web_id.0),
            name: "Client".to_string(),
        };
        assert!(holds_counted_library(&module, &client_ty));

        let alt_ty = Type::Alternative(vec![client_ty, Type::Named("Error".to_string())]);
        assert!(holds_counted_library(&module, &alt_ty));

        let other_ty = Type::ImportedNamed {
            module: bn_types::ModuleId(web_id.0),
            name: "Unknown".to_string(),
        };
        assert!(!holds_counted_library(&module, &other_ty));
    }

    #[test]
    fn descriptor_handle_retains_and_releases() {
        let (module, web_id) = sample_module();
        let client_ty = Type::ImportedNamed {
            module: bn_types::ModuleId(web_id.0),
            name: "Client".to_string(),
        };

        let mut text = crate::ir::LlvmModule::new();
        let mut state = crate::EmissionState::for_tests();
        let operand = LlvmOperand::reg("handle_ptr");

        assert!(emit_if_counted(
            &mut text,
            &module,
            Ownership::Retain,
            &client_ty,
            &operand,
            &mut state
        ));
        assert!(emit_if_counted(
            &mut text,
            &module,
            Ownership::Release,
            &client_ty,
            &operand,
            &mut state
        ));

        let rendered = text.to_string();
        assert!(
            rendered.contains("declare i32 @bn_rt_web_client_retain(i64)"),
            "declares retain: {rendered}"
        );
        assert!(
            rendered.contains("declare i32 @bn_rt_web_client_release(i64)"),
            "declares release: {rendered}"
        );
        assert!(
            rendered.contains("call i32 @bn_rt_web_client_retain("),
            "calls retain: {rendered}"
        );
        assert!(
            rendered.contains("call i32 @bn_rt_web_client_release("),
            "calls release: {rendered}"
        );
    }
}
