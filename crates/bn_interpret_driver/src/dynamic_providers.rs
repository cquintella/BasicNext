// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Resolves and loads dynamic native provider shared objects for `bni run`
//! before `Start` executes (D-6, D-7b, D-7d, D-7e).

use std::collections::BTreeSet;
use std::sync::Arc;

use bn_cli::frontend::Frontend;
use bn_interp::HostEnv;
use bn_interp::native_provider::NativeProvider;
use bn_ir::binding::{HandleBinding, MemberBinding};
use bn_ir::callee::{Callee, CalleeTable};
use bn_ir::{Constant, Instruction, ModuleId};
use bn_native_loader::{LoadRefusal, ProviderRequest, bni_native_home, load_provider};

/// Loads every used native provider not already statically registered on `host`.
///
/// # Errors
///
/// Returns the [`LoadRefusal`] for the first provider that fails verification
/// or loading.
pub(crate) fn load_used_providers(
    frontend: &Frontend,
    host: &mut HostEnv,
) -> Result<(), LoadRefusal> {
    let ir_module = frontend.validated.as_module();
    let used = used_native_modules(ir_module);
    if used.is_empty() {
        return Ok(());
    }
    let native_home = bni_native_home();
    let configured_roots = host.policy().native_roots().to_vec();
    for raw_id in used {
        let module_id = ModuleId(raw_id);
        let Some(table) = ir_module.library_bindings.get(&module_id) else {
            continue;
        };
        if table.archive.is_empty() {
            continue;
        }
        let Some(library_name) = ir_module.standard_library_of(module_id) else {
            continue;
        };
        if host.has_library(library_name) {
            continue;
        }
        let mut symbols: Vec<&str> = Vec::new();
        for binding in table.members.values() {
            if let MemberBinding::Native(native) = binding {
                symbols.push(native.symbol.as_str());
            }
        }
        for HandleBinding::Arc { destructor } in table.handles.values() {
            symbols.push(destructor.as_str());
        }
        symbols.sort_unstable();
        symbols.dedup();
        let request = ProviderRequest {
            archive: &table.archive,
            expected_abi: table.abi.unwrap_or(0),
            expected_hash: table.interface_hash.unwrap_or([0u8; 32]),
            required_symbols: &symbols,
        };
        let loaded = load_provider(native_home.as_deref(), &configured_roots, &request)?;
        let binding_path = frontend
            .graph
            .modules
            .iter()
            .find(|loaded_mod| loaded_mod.id.0 == raw_id)
            .map(|loaded_mod| {
                loaded_mod
                    .path
                    .with_extension("binding")
                    .display()
                    .to_string()
            })
            .unwrap_or_default();
        let provider = NativeProvider::load_dynamic(library_name, &binding_path, table, &loaded)
            .map_err(|diag| LoadRefusal::OpenFailed {
                archive: table.archive.clone(),
                path: loaded.path().to_path_buf(),
                detail: diag.message.to_string(),
            })?;
        host.register_library(
            library_name.to_owned(),
            Arc::new(move || Box::new(provider.clone())),
        );
    }
    Ok(())
}

fn used_native_modules(module: &bn_ir::Module) -> BTreeSet<u32> {
    let callees = CalleeTable::new(module);
    let mut used = BTreeSet::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Instruction::Constant {
                    value: Constant::Function(name),
                    ..
                } = instruction
                    && let Some(Callee::Library {
                        module: lib_id,
                        binding: Some(MemberBinding::Native(_)),
                        ..
                    }) = callees.callee(name)
                {
                    used.insert(lib_id.0);
                }
            }
        }
    }
    used
}
