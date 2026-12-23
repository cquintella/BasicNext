// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Dynamic native provider emission (`bnc --dynamic-libraries`):
//! replaces direct external calls to provider symbols with internal
//! function-pointer slot trampolines and emits `@.bn_dyn_init`, which invokes
//! `bn_rt_native_load_provider` for every used provider before `Start`.

use std::collections::{BTreeMap, BTreeSet};

use bn_ir::Module;
use bn_ir::binding::{HandleBinding, MemberBinding};

use crate::ir::{
    ExternalSignature, InstSink as _, Linkage, LlvmFunction, LlvmGlobal, LlvmInst as I, LlvmModule,
    LlvmOperand as O, LlvmType as T,
};

pub(crate) const DYN_INIT_FN: &str = ".bn_dyn_init";
const LOAD_PROVIDER_FN: &str = "bn_rt_native_load_provider";

/// Emits dynamic-load trampolines, provider metadata tables, and `@.bn_dyn_init`
/// for every used native provider in `module`.
pub(crate) fn emit_dynamic_providers(
    text: &mut LlvmModule,
    module: &Module,
    referenced: &BTreeSet<String>,
) {
    let mut tables = module.library_bindings.iter().collect::<Vec<_>>();
    tables.sort_by_key(|(module_id, _)| module_id.0);

    let mut used_providers = Vec::new();
    for (_, table) in tables {
        if table.archive.is_empty() {
            continue;
        }
        let used = table.members.values().any(|member| match member {
            MemberBinding::Native(native) => referenced.contains(&native.symbol),
            MemberBinding::Body => false,
        });
        if used {
            used_providers.push(table);
        }
    }

    let mut init_calls: Vec<(String, u32, String, String, String, u64)> = Vec::new();
    let mut slot_counter = 0usize;

    for (provider_index, table) in used_providers.iter().enumerate() {
        let mut required_symbols: Vec<String> = Vec::new();
        for binding in table.members.values() {
            if let MemberBinding::Native(native) = binding {
                required_symbols.push(native.symbol.clone());
            }
        }
        for HandleBinding::Arc { destructor } in table.handles.values() {
            required_symbols.push(destructor.clone());
        }
        if required_symbols
            .iter()
            .any(|symbol| symbol == "bn_dispatch_queue_async")
            && referenced.contains("bn_dispatch_ticket_await")
        {
            required_symbols.push("bn_dispatch_ticket_await".to_string());
        }
        required_symbols.sort();
        required_symbols.dedup();

        let mut symbol_slot_globals: BTreeMap<String, String> = BTreeMap::new();
        for symbol in &required_symbols {
            if let Some(sig) = text.take_external_declaration(symbol) {
                let slot_name = format!(".bn_dyn_slot_{slot_counter}");
                slot_counter += 1;
                text.global(LlvmGlobal {
                    name: slot_name.clone(),
                    linkage: Linkage::Internal,
                    thread_local: false,
                    unnamed_addr: false,
                    constant: false,
                    ty: T::Ptr,
                    init: Some(O::Null),
                    align: None,
                    kind: crate::ir::GlobalKind::Storage,
                });
                emit_trampoline(text, &sig, &slot_name);
                symbol_slot_globals.insert(symbol.clone(), slot_name);
            }
        }

        let archive_global = format!(".bn_dyn_arch_{provider_index}");
        text.global(LlvmGlobal::text(&archive_global, &table.archive, true));

        let hash = table.interface_hash.unwrap_or([0u8; 32]);
        let hash_global = format!(".bn_dyn_hash_{provider_index}");
        text.global(LlvmGlobal::c_string(&hash_global, hash.to_vec(), true));

        let mut name_entries: Vec<(T, O)> = Vec::with_capacity(required_symbols.len());
        let mut slot_entries: Vec<(T, O)> = Vec::with_capacity(required_symbols.len());
        for (sym_index, symbol) in required_symbols.iter().enumerate() {
            let sym_name_global = format!(".bn_dyn_symname_{provider_index}_{sym_index}");
            text.global(LlvmGlobal::text(&sym_name_global, symbol, true));
            name_entries.push((T::Ptr, O::global(sym_name_global)));
            let slot_operand = symbol_slot_globals.get(symbol).map_or(O::Null, O::global);
            slot_entries.push((T::Ptr, slot_operand));
        }

        let names_array_global = format!(".bn_dyn_symnames_{provider_index}");
        text.global(LlvmGlobal {
            name: names_array_global.clone(),
            linkage: Linkage::Private,
            thread_local: false,
            unnamed_addr: true,
            constant: true,
            ty: T::Array(name_entries.len(), Box::new(T::Ptr)),
            init: Some(O::ConstArray(name_entries)),
            align: None,
            kind: crate::ir::GlobalKind::Storage,
        });

        let slots_array_global = format!(".bn_dyn_symslots_{provider_index}");
        text.global(LlvmGlobal {
            name: slots_array_global.clone(),
            linkage: Linkage::Private,
            thread_local: false,
            unnamed_addr: true,
            constant: true,
            ty: T::Array(slot_entries.len(), Box::new(T::Ptr)),
            init: Some(O::ConstArray(slot_entries)),
            align: None,
            kind: crate::ir::GlobalKind::Storage,
        });

        let count = u64::try_from(required_symbols.len()).unwrap_or(0);
        init_calls.push((
            archive_global,
            table.abi.unwrap_or(0),
            hash_global,
            names_array_global,
            slots_array_global,
            count,
        ));
    }

    if !init_calls.is_empty() {
        text.declare_external(ExternalSignature {
            name: LOAD_PROVIDER_FN.to_owned(),
            ret: T::Void,
            params: vec![T::Ptr, T::I32, T::Ptr, T::Ptr, T::Ptr, T::I64],
            variadic: false,
        });
    }

    let mut init_fn = LlvmFunction::new_definition(DYN_INIT_FN, T::Void, Vec::new());
    init_fn.set_linkage("internal");
    text.blank();
    text.begin_function(init_fn);
    text.label("entry");
    for (archive_g, abi, hash_g, names_g, slots_g, count) in init_calls {
        text.emit(I::call(
            T::Void,
            LOAD_PROVIDER_FN,
            vec![
                (T::Ptr, O::global(archive_g)),
                (T::I32, O::uint(u64::from(abi))),
                (T::Ptr, O::global(hash_g)),
                (T::Ptr, O::global(names_g)),
                (T::Ptr, O::global(slots_g)),
                (T::I64, O::uint(count)),
            ],
        ));
    }
    text.emit(I::Ret { val: None });
    text.end_function();
}

fn emit_trampoline(text: &mut LlvmModule, sig: &ExternalSignature, slot_global: &str) {
    let params: Vec<(T, String)> = sig
        .params
        .iter()
        .enumerate()
        .map(|(index, ty)| (ty.clone(), format!("a{index}")))
        .collect();
    let call_args: Vec<(T, O)> = params
        .iter()
        .map(|(ty, name)| (ty.clone(), O::reg(name)))
        .collect();
    let mut func = LlvmFunction::new_definition(&sig.name, sig.ret.clone(), params);
    func.set_linkage("internal");
    text.blank();
    text.begin_function(func);
    text.label("entry");
    text.assign("fn_ptr", I::load(T::Ptr, O::global(slot_global)));
    if sig.ret == T::Void {
        text.emit(I::call_operand(T::Void, O::reg("fn_ptr"), call_args));
        text.emit(I::Ret { val: None });
    } else {
        text.assign(
            "res",
            I::call_operand(sig.ret.clone(), O::reg("fn_ptr"), call_args),
        );
        text.emit(I::Ret {
            val: Some((sig.ret.clone(), O::reg("res"))),
        });
    }
    text.end_function();
}
