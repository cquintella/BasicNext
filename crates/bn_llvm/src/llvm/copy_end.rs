// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The end of the program copy of a task or a callback (`0.7.md`, "Isolation
//! and conformance"): what its `STATIC` fields and its objects still hold is
//! released, and no `DESTRUCTOR` runs. The runtime then frees the objects
//! themselves (`bn_rt_copy_release`).

use super::arc_ops::{self, Ownership};
use super::arc_runtime::{FAILING_GLOBAL, struct_destroy_storage_witness_name};
use super::{
    EmissionState, Function, Instruction, LoweringAnalysis, Module, Type, llvm_type, runtime_abi,
    static_global_name, vtables,
};
use crate::ir::{
    ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use std::collections::BTreeMap;

const STATICS_RELEASE: &str = "bn_statics_release";
const OBJECT_RELEASE: &str = "bn_copy_object_release";

/// The functions a trampoline hands to the runtime when its copy ends.
pub(crate) struct CopyEnd {
    statics: bool,
    objects: bool,
}

impl CopyEnd {
    /// Defines them for a module that has a task or a callback; `uses_arc`
    /// tells whether it has objects.
    pub(crate) fn emit(
        text: &mut crate::ir::LlvmModule,
        module: &Module,
        functions: &[(&Function, LoweringAnalysis<'_>)],
        uses_arc: bool,
    ) -> Self {
        let statics = owning_statics(module, functions);
        if !statics.is_empty() {
            emit_statics_release(text, module, &statics);
        }
        if uses_arc {
            text.blank();
            text.function(object_release());
        }
        let end = Self {
            statics: !statics.is_empty(),
            objects: uses_arc,
        };
        if end.needed() {
            crate::ir::write_declarations(text, &[&runtime_abi::COPY_RELEASE]);
        }
        end
    }

    fn needed(&self) -> bool {
        self.statics || self.objects
    }

    /// Releases what the copy holds. The flag of a run that failed is up
    /// meanwhile: the destruction of an object then runs no `DESTRUCTOR`.
    pub(crate) fn call(&self, text: &mut crate::ir::LlvmModule) {
        if !self.needed() {
            return;
        }
        let given = |defined: bool, symbol: &str| {
            if defined {
                O::global(symbol)
            } else {
                O::null()
            }
        };
        let flag = |up: bool| I::store(T::I1, O::bool(up), O::global(FAILING_GLOBAL));
        text.emit(flag(true));
        text.emit(runtime_abi::COPY_RELEASE.call([
            given(self.statics, STATICS_RELEASE),
            given(self.objects, OBJECT_RELEASE),
        ]));
        text.emit(flag(false));
    }
}

/// The global and the type of each `STATIC` field that owns what it holds,
/// among those the program stores to.
fn owning_statics(
    module: &Module,
    functions: &[(&Function, LoweringAnalysis<'_>)],
) -> Vec<(String, Type)> {
    let mut fields = BTreeMap::new();
    let stores = functions
        .iter()
        .flat_map(|(function, _)| &function.blocks)
        .flat_map(|block| &block.instructions);
    for instruction in stores {
        let (Instruction::StoreStatic { target, ty, .. }
        | Instruction::LoadStatic { target, ty, .. }) = instruction
        else {
            continue;
        };
        let bn_ir::StaticRef { class, field } = &**target;
        let owns_struct_storage = crate::alternative_structs::storage_owner(module, ty)
            .is_some_and(|owner| !crate::layout::struct_managed_fields(module, &owner).is_empty());
        if (arc_ops::holds_references(module, ty) || owns_struct_storage)
            && !module.static_is_weak(class, field)
        {
            let global = static_global_name(class, field);
            fields.insert(global.trim_start_matches('@').to_owned(), ty.clone());
        }
    }
    fields.into_iter().collect()
}

fn emit_statics_release(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    statics: &[(String, Type)],
) {
    let mut function = LlvmFunction::new_definition(STATICS_RELEASE, T::Void, Vec::new());
    function.set_linkage("private");
    text.blank();
    text.begin_function(function);
    let mut state = EmissionState::empty();
    for (index, (global, ty)) in statics.iter().enumerate() {
        let Some(value_ty) = llvm_type(ty) else {
            continue;
        };
        let held = format!("static{index}");
        text.assign(&held, I::load(value_ty, O::global(global)));
        let held = O::reg(held);
        if arc_ops::holds_references(module, ty) {
            arc_ops::emit_ownership(text, module, Ownership::Release, ty, &held, &mut state);
        }
        if let Some(owner) = crate::alternative_structs::storage_owner(module, ty) {
            // The buffers of the vectors inside the `STRUCT`.
            let dispose = struct_destroy_storage_witness_name(&owner);
            let pointer = crate::alternative_structs::payload(text, ty, &held);
            text.emit(I::call(T::Void, &dispose, vec![(T::Ptr, pointer)]));
        } else if let Some(elements) = super::struct_elements::elements(module, ty) {
            let start = format!("static{index}_elements");
            text.assign(&start, I::extract(crate::layout::vector_ty(), held, 0));
            elements.emit_end(text, &O::reg(start));
        }
    }
    text.emit(I::Ret { val: None });
    text.end_function();
    let _ = state.control_flow.resolve(text);
}

/// Releases the fields of `%object`: the destruction in slot 0 of its class
/// table. A region (null class) and a class with an empty slot hold nothing.
fn object_release() -> LlvmFunction {
    let reg = |name: &str| O::reg(name);
    let null = |value: &str| I::icmp(ICmpCond::Eq, T::Ptr, O::reg(value), O::null());
    let params = vec![(T::Ptr, "object".to_owned())];
    let mut function = LlvmFunction::new_definition(OBJECT_RELEASE, T::Void, params);
    function.set_linkage("private");
    let entry = function.add_block("entry");
    entry.push_assign("class", I::load(T::Ptr, reg("object")));
    entry.push_assign("region", null("class"));
    entry.terminate(I::cond_br(reg("region"), "done", "lookup"));
    let lookup = function.add_block("lookup");
    let offset = O::int(vtables::slot_offset(vtables::DESTROY_SLOT));
    lookup.push_assign("slot", I::gep(T::I8, reg("class"), vec![(T::I64, offset)]));
    lookup.push_assign("drop", I::load(T::Ptr, reg("slot")));
    lookup.push_assign("nodrop", null("drop"));
    lookup.terminate(I::cond_br(reg("nodrop"), "done", "run"));
    let run = function.add_block("run");
    let object = vec![(T::Ptr, reg("object"))];
    run.push_assign("from", I::call_operand(T::I64, reg("drop"), object));
    super::arc_runtime::drain_waiting(&mut function, "done");
    function.add_block("done").terminate(I::Ret { val: None });
    function
}
