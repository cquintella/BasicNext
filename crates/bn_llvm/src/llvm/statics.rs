// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `STATIC` storage of a native program: the field globals, the class
//! initialization flags, and the reset that gives each `ASYNC` task its own
//! copy (`0.7.md`, "Isolation and conformance").
//!
//! Every global here is `thread_local`, so concurrent tasks never share a
//! field. Queues reuse worker threads, so the trampoline also calls the
//! reset before each task, as `bni` starts each task on a fresh module copy.
//! A library callback may run on the thread of the program that called the
//! library, so its trampoline saves the globals first and restores them last.
//! The reset, not the initializer, stores a value that holds the address of
//! another global (vector rows, a `STRUCT` block): a thread-local address is
//! per thread, not a link-time constant.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{
    CastOp, ICmpCond, InstSink as _, LlvmFunction, LlvmGlobal, LlvmInst as I, LlvmOperand as O,
    LlvmType as T,
};
use std::collections::{BTreeMap, HashSet};

pub(crate) const STATICS_RESET: &str = "bn_statics_reset";
const STATICS_SAVE: &str = "bn_statics_save";
const STATICS_RESTORE: &str = "bn_statics_restore";
pub(crate) const STATICS_ACCOUNT: &str = "bn_statics_account";

/// What a global holds before `Start`.
enum Initial {
    Value(O),
    /// The storage of a fixed vector of this type, zeroed and linked.
    Vector(Type),
    AlternativeVectors(Type),
}

/// Each `STATIC` global (name without `@`), its type, and its value before
/// `Start`, ordered by field so the emitted text is deterministic.
pub(crate) struct StaticState {
    globals: Vec<(String, T, Initial)>,
    counted_fields: Vec<(String, Type)>,
}

impl StaticState {
    /// One scan of every function of `module`, shared by the preamble (which
    /// defines the reset) and `Start` (which calls it).
    pub(crate) fn collect(module: &Module) -> Self {
        let mut fields = BTreeMap::new();
        let mut counted_fields = BTreeMap::new();
        for instruction in module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
        {
            match instruction {
                Instruction::LoadStatic { target, ty, .. }
                | Instruction::StoreStatic { target, ty, .. } => {
                    let bn_ir::StaticRef { class, field } = &**target;
                    if let Some(globals) = field_globals(module, class, field, ty) {
                        fields.insert((class.clone(), field.clone()), globals);
                    }
                    if !module.static_is_weak(class, field)
                        && type_may_hold_library_handle(module, ty)
                    {
                        let slot = static_global_name(class, field)
                            .trim_start_matches('@')
                            .to_owned();
                        counted_fields.insert((class.clone(), field.clone()), (slot, ty.clone()));
                    }
                }
                Instruction::EnsureClass { class, .. } => {
                    let flag = class_init_flag(class).trim_start_matches('@').to_owned();
                    let globals = vec![(flag, T::I8, Initial::Value(O::zero_initializer()))];
                    fields.insert((class.clone(), String::new()), globals);
                }
                _ => {}
            }
        }
        Self {
            globals: fields.into_values().flatten().collect(),
            counted_fields: counted_fields.into_values().collect(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.globals.is_empty()
    }

    pub(crate) fn has_counted_library_roots(&self) -> bool {
        !self.counted_fields.is_empty()
    }

    /// Defines the zeroed thread-local globals, `bn_statics_reset`, and (when
    /// any `STATIC` field can hold a counted library handle) `bn_statics_account`.
    pub(crate) fn emit(&self, text: &mut crate::ir::LlvmModule, module: &Module) {
        if self.is_empty() {
            return;
        }
        let mut reset = LlvmFunction::new_definition(STATICS_RESET, T::Void, Vec::new());
        reset.set_linkage("private");
        for (name, ty, _) in &self.globals {
            let global = LlvmGlobal::variable(name, ty.clone(), O::zero_initializer());
            text.global(
                global
                    .with_linkage(crate::ir::Linkage::Internal)
                    .thread_local(),
            );
        }
        text.blank();
        text.begin_function(reset);
        for (name, ty, initial) in &self.globals {
            let global = O::global(name);
            match initial {
                Initial::Vector(vector) => struct_elements::emit_new(text, module, vector, &global),
                Initial::AlternativeVectors(ty) => {
                    crate::alternative_vectors::initialize(text, module, ty, &global, None);
                }
                Initial::Value(O::ZeroInitializer) if matches!(ty, T::Array(..)) => {
                    vectors::emit_zero(text, ty, global);
                }
                Initial::Value(value) => text.emit(I::store(ty.clone(), value.clone(), global)),
            }
        }
        text.emit(I::Ret { val: None });
        text.end_function();

        if self.has_counted_library_roots() {
            self.emit_account(text, module);
        }
    }

    /// The block that keeps every global while a callback runs on its own copy.
    fn block(&self) -> T {
        T::Struct(self.globals.iter().map(|(_, ty, _)| ty.clone()).collect())
    }

    /// The size of [`Self::block`] in bytes, which the target decides.
    pub(crate) fn emit_block_bytes(&self, text: &mut crate::ir::LlvmModule) -> O {
        if self.is_empty() {
            return O::int(0);
        }
        text.assign(
            "statics_end",
            I::gep(self.block(), O::null(), vec![(T::I64, O::int(1))]),
        );
        let end = I::cast(CastOp::PtrToInt, T::Ptr, O::reg("statics_end"), T::I64);
        text.assign("statics_bytes", end);
        O::reg("statics_bytes")
    }

    /// Defines the two functions that copy every global to a block and back.
    /// The globals keep their addresses, so a value that points into one stays
    /// right.
    pub(crate) fn emit_exchange(&self, text: &mut crate::ir::LlvmModule) {
        for (symbol, saves) in [(STATICS_SAVE, true), (STATICS_RESTORE, false)] {
            let params = vec![(T::Ptr, "block".to_owned())];
            let mut function = LlvmFunction::new_definition(symbol, T::Void, params);
            function.set_linkage("private");
            text.blank();
            text.begin_function(function);
            for (index, (name, ty, _)) in self.globals.iter().enumerate() {
                let place = format!("place{index}");
                let field = vec![(T::I64, O::int(0)), (T::I32, O::uint(index as u64))];
                text.assign(&place, I::gep(self.block(), O::reg("block"), field));
                let end = format!("end{index}");
                let next = vec![(T::I64, O::int(1))];
                text.assign(&end, I::gep(ty.clone(), O::null(), next));
                let bytes = format!("bytes{index}");
                let size = I::cast(CastOp::PtrToInt, T::Ptr, O::reg(&end), T::I64);
                text.assign(&bytes, size);
                let (target, source) = if saves {
                    (O::reg(&place), O::global(name))
                } else {
                    (O::global(name), O::reg(&place))
                };
                vectors::memcpy(text, target, source, O::reg(&bytes));
            }
            text.emit(I::Ret { val: None });
            text.end_function();
        }
    }

    fn emit_account(&self, text: &mut crate::ir::LlvmModule, module: &Module) {
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: crate::runtime_abi::ARC_ACCOUNT_STATIC.name.to_string(),
            ret: T::Void,
            params: vec![T::I64],
            variadic: false,
        });
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: crate::runtime_abi::ARC_ACCOUNT_VISIT.name.to_string(),
            ret: T::I32,
            params: vec![T::I64],
            variadic: false,
        });
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: "bn_rt_arc_account_push".to_owned(),
            ret: T::Void,
            params: vec![T::Ptr, T::Ptr],
            variadic: false,
        });
        text.declare_external(crate::ir::abi::ExternalSignature {
            name: "bn_rt_arc_account_drain".to_owned(),
            ret: T::Void,
            params: Vec::new(),
            variadic: false,
        });
        let mut pending_owners = Vec::<(String, bool)>::new();
        let mut scheduled_owners = HashSet::<String>::new();
        let mut account = LlvmFunction::new_definition(STATICS_ACCOUNT, T::Void, Vec::new());
        account.set_linkage("private");
        text.blank();
        text.begin_function(account);
        let mut state = crate::EmissionState::empty();
        for (index, (name, ty)) in self.counted_fields.iter().enumerate() {
            let Some(val_ty) = llvm_type(ty) else {
                continue;
            };
            let loaded = format!("stacc_val_{index}");
            text.assign(&loaded, I::load(val_ty, O::global(name)));
            emit_account_value(
                text,
                module,
                ty,
                &O::reg(&loaded),
                &mut state,
                &mut pending_owners,
                &mut scheduled_owners,
            );
        }
        text.emit(I::call(T::Void, "bn_rt_arc_account_drain", Vec::new()));
        text.emit(I::Ret { val: None });
        text.end_function();
        let _ = state.control_flow.resolve(text);

        while let Some((owner, is_struct)) = pending_owners.pop() {
            emit_account_owner(
                text,
                module,
                &owner,
                is_struct,
                &mut pending_owners,
                &mut scheduled_owners,
            );
        }
    }
}

pub(crate) fn has_counted_library_statics(module: &Module) -> bool {
    StaticState::collect(module).has_counted_library_roots()
}

pub(crate) fn reset_call() -> I {
    I::call(T::Void, STATICS_RESET, Vec::new())
}

pub(crate) fn save_call(block: O) -> I {
    I::call(T::Void, STATICS_SAVE, vec![(T::Ptr, block)])
}

pub(crate) fn restore_call(block: O) -> I {
    I::call(T::Void, STATICS_RESTORE, vec![(T::Ptr, block)])
}

pub(crate) fn account_call() -> I {
    I::call(T::Void, STATICS_ACCOUNT, Vec::new())
}

fn type_may_hold_library_handle(module: &Module, ty: &Type) -> bool {
    let mut visited = HashSet::new();
    type_may_hold_library_handle_inner(module, ty, &mut visited)
}

fn type_may_hold_library_handle_inner(
    module: &Module,
    ty: &Type,
    visited: &mut HashSet<String>,
) -> bool {
    if arc_ops::library_ownership::is_counted_library_handle(module, ty)
        || crate::type_names::is_interface_type(module, ty)
    {
        return true;
    }
    match ty {
        Type::Alternative(members) => members
            .iter()
            .any(|m| type_may_hold_library_handle_inner(module, m, visited)),
        Type::Vector { element, .. } => {
            type_may_hold_library_handle_inner(module, element, visited)
        }
        _ => {
            let owner = struct_owner(module, ty).or_else(|| arc::class_name(ty));
            let Some(owner) = owner else {
                return false;
            };
            if !visited.insert(owner.clone()) {
                return false;
            }
            let holds = class_layout_fields(module, &owner).iter().any(|field| {
                !module.field_is_weak(&field.reference)
                    && type_may_hold_library_handle_inner(module, &field.ty, visited)
            });
            visited.remove(&owner);
            holds
        }
    }
}

fn account_owner_fn_name(owner: &str) -> String {
    format!(
        "bn_statics_account_owner_{}",
        crate::names::sanitize_symbol(owner)
    )
}

fn emit_account_owner(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    owner: &str,
    is_struct: bool,
    pending_owners: &mut Vec<(String, bool)>,
    scheduled_owners: &mut HashSet<String>,
) {
    let mut function = LlvmFunction::new_definition(
        account_owner_fn_name(owner),
        T::Void,
        vec![(T::Ptr, "obj".to_owned())],
    );
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let mut state = crate::EmissionState::empty();
    let obj = O::reg("obj");
    let tag = fresh(&mut state, "stobj");
    let done = format!("{tag}_done");
    let walk = format!("{tag}_walk");
    let non_null = if is_struct {
        walk.clone()
    } else {
        format!("{tag}_visit")
    };
    text.assign(
        format!("{tag}_null"),
        I::icmp(ICmpCond::Eq, T::Ptr, obj.clone(), O::null()),
    );
    text.emit(I::CondBr {
        cond: O::reg(format!("{tag}_null")),
        true_dest: done.clone(),
        false_dest: non_null.clone(),
    });
    if !is_struct {
        state.control_flow.label(text, non_null);
        text.assign(
            format!("{tag}_idptr"),
            I::GetElementPtr {
                inbounds: false,
                elem_ty: T::I8,
                ptr: obj.clone(),
                indices: vec![(T::I64, O::int(8))],
            },
        );
        text.assign(
            format!("{tag}_id"),
            I::load(T::I64, O::reg(format!("{tag}_idptr"))),
        );
        text.assign(
            format!("{tag}_first"),
            I::call(
                T::I32,
                crate::runtime_abi::ARC_ACCOUNT_VISIT.name,
                vec![(T::I64, O::reg(format!("{tag}_id")))],
            ),
        );
        text.assign(
            format!("{tag}_visit_ok"),
            I::icmp(
                ICmpCond::Ne,
                T::I32,
                O::reg(format!("{tag}_first")),
                O::int(0),
            ),
        );
        text.emit(I::CondBr {
            cond: O::reg(format!("{tag}_visit_ok")),
            true_dest: walk.clone(),
            false_dest: done.clone(),
        });
    }
    state.control_flow.label(text, walk);
    for field in class_layout_fields(module, owner) {
        if module.field_is_weak(&field.reference)
            || !type_may_hold_library_handle(module, &field.ty)
        {
            continue;
        }
        let Some(offset) = field_byte_offset(module, &field.reference) else {
            continue;
        };
        let Some(field_llvm) = llvm_type(&field.ty) else {
            continue;
        };
        let ftag = fresh(&mut state, "stfld");
        text.assign(
            format!("{ftag}_ptr"),
            I::GetElementPtr {
                inbounds: false,
                elem_ty: T::I8,
                ptr: obj.clone(),
                indices: vec![(T::I32, O::int(i64::from(offset)))],
            },
        );
        let field_value = if struct_owner(module, &field.ty).is_some() {
            O::reg(format!("{ftag}_ptr"))
        } else {
            text.assign(&ftag, I::load(field_llvm, O::reg(format!("{ftag}_ptr"))));
            O::reg(&ftag)
        };
        emit_account_value(
            text,
            module,
            &field.ty,
            &field_value,
            &mut state,
            pending_owners,
            scheduled_owners,
        );
    }
    text.emit(I::Br { dest: done.clone() });
    state.control_flow.label(text, done);
    text.emit(I::Ret { val: None });
    text.end_function();
    let _ = state.control_flow.resolve(text);
}

fn emit_account_value(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    ty: &Type,
    operand: &O,
    state: &mut crate::EmissionState,
    pending_owners: &mut Vec<(String, bool)>,
    scheduled_owners: &mut HashSet<String>,
) {
    if arc_ops::library_ownership::is_counted_library_handle(module, ty)
        || crate::type_names::is_interface_type(module, ty)
    {
        let tag = fresh(state, "stacc");
        let handle = if llvm_type(ty) == Some(crate::layout::handle_result_ty()) {
            let union = crate::layout::handle_result_ty();
            text.assign(
                format!("{tag}_err"),
                I::extract(union.clone(), operand.clone(), 0),
            );
            text.assign(format!("{tag}_raw"), I::extract(union, operand.clone(), 2));
            text.assign(
                format!("{tag}_hdl"),
                I::select(
                    O::reg(format!("{tag}_err")),
                    T::I64,
                    O::int(0),
                    O::reg(format!("{tag}_raw")),
                ),
            );
            O::reg(format!("{tag}_hdl"))
        } else if crate::type_names::boxed_library_handle_class(module, ty).is_some()
            || crate::type_names::is_interface_type(module, ty)
        {
            crate::arc_ops::library_ownership::emit_unbox_library_handle(
                text,
                operand.clone(),
                format!("{tag}_hdl"),
            );
            O::reg(format!("{tag}_hdl"))
        } else {
            text.assign(
                format!("{tag}_hdl"),
                I::cast(CastOp::PtrToInt, T::Ptr, operand.clone(), T::I64),
            );
            O::reg(format!("{tag}_hdl"))
        };
        text.emit(I::call(
            T::Void,
            crate::runtime_abi::ARC_ACCOUNT_STATIC.name,
            vec![(T::I64, handle)],
        ));
        return;
    }
    if let Type::Vector {
        element,
        dimensions,
    } = ty
        && type_may_hold_library_handle(module, element)
    {
        // The dimensions of a field are in its type.
        let Some((Some(count), rest)) = dimensions
            .split_first()
            .map(|(first, rest)| (first.fixed(), rest))
        else {
            return;
        };
        let item = if rest.is_empty() {
            (**element).clone()
        } else {
            Type::Vector {
                element: element.clone(),
                dimensions: rest.to_vec(),
            }
        };
        let Some(vec_ty) = llvm_type(ty) else {
            return;
        };
        let Some(item_ty) = llvm_type(&item) else {
            return;
        };
        let tag = fresh(state, "stvec");
        let done = format!("{tag}_done");
        let walk = format!("{tag}_walk");
        text.assign(
            format!("{tag}_data"),
            I::extract(vec_ty, operand.clone(), 0),
        );
        text.assign(
            format!("{tag}_null"),
            I::icmp(
                ICmpCond::Eq,
                T::Ptr,
                O::reg(format!("{tag}_data")),
                O::null(),
            ),
        );
        text.emit(I::CondBr {
            cond: O::reg(format!("{tag}_null")),
            true_dest: done.clone(),
            false_dest: walk.clone(),
        });
        state.control_flow.label(text, walk.clone());
        let data = O::reg(format!("{tag}_data"));
        let count_len = usize::try_from(count).unwrap_or(0);
        super::counted_loop::emit_counted_loop(text, state, &walk, count_len, |text, state, at| {
            let elem = format!("{walk}_elem");
            text.assign(
                format!("{elem}_ptr"),
                I::GetElementPtr {
                    inbounds: true,
                    elem_ty: item_ty.clone(),
                    ptr: data.clone(),
                    indices: vec![(T::I64, at.clone())],
                },
            );
            text.assign(
                &elem,
                I::load(item_ty.clone(), O::reg(format!("{elem}_ptr"))),
            );
            emit_account_value(
                text,
                module,
                &item,
                &O::reg(&elem),
                state,
                pending_owners,
                scheduled_owners,
            );
        });
        text.emit(I::Br { dest: done.clone() });
        state.control_flow.label(text, done);
        return;
    }
    let owner_kind = struct_owner(module, ty)
        .map(|owner| (owner, true))
        .or_else(|| arc::class_name(ty).map(|owner| (owner, false)));
    if let Some((owner, is_struct)) = owner_kind {
        if llvm_type(ty) != Some(T::Ptr) {
            return;
        }
        if scheduled_owners.insert(owner.clone()) {
            pending_owners.push((owner.clone(), is_struct));
        }
        text.emit(I::call(
            T::Void,
            "bn_rt_arc_account_push",
            vec![
                (T::Ptr, operand.clone()),
                (T::Ptr, O::global(account_owner_fn_name(&owner))),
            ],
        ));
    }
}

/// The globals of one field: its value `bn_st_…`; a fixed vector adds its
/// elements `bn_sv_…` and the copy of replaced elements `bn_svp_…`; a
/// `STRUCT` adds its block `bn_sv_…`. `None` for a type with no native
/// storage, which `validate_for` already refused.
fn field_globals(
    module: &Module,
    class: &str,
    field: &str,
    ty: &Type,
) -> Option<Vec<(String, T, Initial)>> {
    let value_ty = llvm_type(ty)?;
    let slot = static_global_name(class, field)
        .trim_start_matches('@')
        .to_owned();
    let suffix = slot.trim_start_matches("bn_st_").to_owned();
    let (storage, kept) = (format!("bn_sv_{suffix}"), format!("bn_svp_{suffix}"));
    let zero = || Initial::Value(O::zero_initializer());
    if let Some((array, count)) = struct_elements::storage_of(module, ty) {
        let fat = O::ConstStruct(vec![
            (T::Ptr, O::global(&storage)),
            (T::I32, O::uint(count)),
        ]);
        return Some(vec![
            (storage, array.clone(), Initial::Vector(ty.clone())),
            (kept, array, Initial::Vector(ty.clone())),
            (slot, crate::layout::vector_ty(), Initial::Value(fat)),
        ]);
    }
    let mut aggregates = Vec::new();
    if let Some((_, owner)) = crate::alternative_structs::member(module, ty) {
        let name = format!("bn_ss_{suffix}");
        let storage_type = crate::return_storage::struct_storage_type(module, &owner);
        aggregates.push((name, storage_type, zero()));
    }
    if crate::alternative_vectors::has_member(ty) {
        let storage_type = crate::alternative_vectors::frame_layout(module, ty);
        aggregates.extend([
            (
                storage.clone(),
                storage_type.clone(),
                Initial::AlternativeVectors(ty.clone()),
            ),
            (
                kept.clone(),
                storage_type,
                Initial::AlternativeVectors(ty.clone()),
            ),
        ]);
    }
    if !aggregates.is_empty() {
        aggregates.push((slot, value_ty, zero()));
        return Some(aggregates);
    }
    if let Some(owner) = struct_owner(module, ty) {
        // A block too large for the host's `usize` gets no global, so the
        // build stops at the undefined symbol instead of storing less.
        let bytes = usize::try_from(class_instance_bytes(module, &owner)).ok()?;
        let block = O::global(&storage);
        return Some(vec![
            (storage, T::Array(bytes, Box::new(T::I8)), zero()),
            (slot, T::Ptr, Initial::Value(block)),
        ]);
    }
    Some(vec![(slot, value_ty, zero())])
}
