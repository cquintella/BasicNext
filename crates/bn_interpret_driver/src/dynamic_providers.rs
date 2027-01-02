// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Resolves and loads dynamic native provider shared objects before a
//! program runs: `bni run` and `bni eval` before `Start`, an interactive
//! session before each turn.

use std::sync::Arc;

use bn_cli::frontend::Frontend;
use bn_cli::native_archive::refuse_chosen_native_code;
use bn_interp::HostEnv;
use bn_interp::InteractiveSession;
use bn_interp::native_provider::{NativeProvider, StructLayouts};
use bn_interp::provider::ProviderFactory;
use bn_ir::ModuleId;
use bn_ir::binding::{BindingTable, HandleBinding, MemberBinding, library_info_symbol};
use bn_native_loader::{
    LibraryOrigin, LoadRefusal, ProviderRequest, bni_native_home, load_provider,
};

/// Loads every used native provider not already registered on `host`, and
/// checks the interface of each one linked into the binary.
///
/// # Errors
///
/// Returns the [`LoadRefusal`] for the first provider that fails verification
/// or loading.
pub(crate) fn load_used_providers(
    frontend: &Frontend,
    host: &mut HostEnv,
) -> Result<(), LoadRefusal> {
    for (name, factory) in resolve_used_providers(frontend, host)? {
        host.register_library(name, factory);
    }
    Ok(())
}

/// Loads every native provider a turn uses that `session` does not hold yet,
/// so a library imported in an interactive session runs as it does under
/// `bni run`.
///
/// # Errors
///
/// Returns the [`LoadRefusal`] for the first provider that fails verification
/// or loading; the session is left without that provider.
pub(crate) fn load_session_providers(
    frontend: &Frontend,
    session: &mut InteractiveSession,
) -> Result<(), LoadRefusal> {
    let host = session.host();
    let loaded = resolve_used_providers(frontend, host)?;
    for (name, factory) in loaded {
        session.register_library(name, factory);
    }
    Ok(())
}

/// Verifies and opens the shared object of every native library `frontend`
/// calls that `host` does not hold yet, and returns one provider factory per
/// library. A library linked into the binary has no shared object: only its
/// interface hash is checked.
fn resolve_used_providers(
    frontend: &Frontend,
    host: &HostEnv,
) -> Result<Vec<(String, ProviderFactory)>, LoadRefusal> {
    let policy = host.policy();
    if policy.library_origin() == LibraryOrigin::HomeOnly {
        refuse_chosen_native_code(frontend)?;
    }
    let mut loaded_providers = Vec::new();
    let ir_module = frontend.validated.as_module();
    let used = bn_cli::native_archive::used_library_modules(ir_module);
    if used.is_empty() {
        return Ok(loaded_providers);
    }
    let native_home = bni_native_home();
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
            if let Some(found) = host.linked_interface(library_name) {
                require_interface(table, found)?;
            }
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
        let tasks = table.task_symbols();
        if let Some(tasks) = &tasks {
            symbols.push(&tasks.wait);
        }
        symbols.sort_unstable();
        symbols.dedup();
        let request = ProviderRequest {
            archive: &table.archive,
            expected_abi: table.abi.unwrap_or(0),
            expected_hash: table.interface_hash.unwrap_or([0u8; 32]),
            required_symbols: &symbols,
        };
        let loaded = load_provider(
            native_home.as_deref(),
            policy.native_roots(),
            policy.library_origin(),
            &request,
        )?;
        let module = frontend
            .graph
            .modules
            .iter()
            .find(|loaded_mod| loaded_mod.id.0 == raw_id);
        let binding_path = module
            .map(|loaded_mod| {
                loaded_mod
                    .path
                    .with_extension("binding")
                    .display()
                    .to_string()
            })
            .unwrap_or_default();
        let structs = module.map(struct_layouts).unwrap_or_default();
        let provider =
            NativeProvider::load_dynamic(library_name, &binding_path, table, &loaded, &structs)
                .map_err(|diag| LoadRefusal::OpenFailed {
                    archive: table.archive.clone(),
                    path: loaded.path().to_path_buf(),
                    detail: diag.message.to_string(),
                })?;
        let factory: ProviderFactory = Arc::new(move || Box::new(provider.clone()));
        loaded_providers.push((library_name.to_owned(), factory));
    }
    Ok(loaded_providers)
}

/// Refuses a library linked into the binary whose interface hash, `found`, is
/// not the one of the module the program imports, `table`.
fn require_interface(table: &BindingTable, found: [u8; 32]) -> Result<(), LoadRefusal> {
    match table.interface_hash {
        Some(expected) if expected != found => Err(LoadRefusal::InterfaceHashMismatch {
            archive: table.archive.clone(),
            symbol: library_info_symbol(&table.archive),
            found,
            expected,
        }),
        _ => Ok(()),
    }
}

/// The field layout of every `STRUCT` `module` exports with C ABI storage, by
/// name, as the frontend's binding resolver reads them.
fn struct_layouts(module: &bn_frontend::module_graph::LoadedModule) -> StructLayouts {
    bn_frontend::binding_resolve::ParsedModule::from_program(Arc::clone(&module.program))
        .structs()
        .map(|def| {
            let layout = def
                .fields
                .iter()
                .map(|field| field.kind.abi_kind())
                .collect();
            (def.name.clone(), layout)
        })
        .collect()
}
