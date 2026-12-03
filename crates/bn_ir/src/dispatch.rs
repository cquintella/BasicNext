// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If applicable, see the MPL-2.0 license.

//! Shared dynamic method resolution across compiler, interpreter, and backends.
//!
//! Evaluates virtual dispatch against the inheritance hierarchy in [`ClassModel`].

use std::collections::BTreeSet;

use crate::{Module, ModuleId, binding::MemberBinding};

/// How one implementing class satisfies a virtual or interface method.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DispatchTarget<'a> {
    /// A Basic Next function defined in `module.functions`.
    Body(&'a str),
    /// A bodyless native method declared in `module.library_bindings`.
    Native { module: ModuleId, member: String },
}

/// Resolves the symbol name for `method` given the runtime class of the receiver.
///
/// Walks the ancestors of `runtime_class` from most-derived to least-derived.
/// Returns the first function symbol `{Ancestor}.{method}` defined in `module.functions`.
#[must_use]
pub fn resolve_method<'a>(
    module: &'a Module,
    runtime_class: &str,
    method: &str,
) -> Option<&'a str> {
    for ancestor in module.class_model.ancestors(runtime_class) {
        let symbol = format!("{ancestor}.{method}");
        if let Some(function) = module.functions.iter().find(|f| f.name == symbol) {
            return Some(&function.name);
        }
    }
    None
}

/// Every class a receiver of static type `static_type` (a class or an
/// interface) can have at run time, paired with how `method` resolves for it
/// (either a BN body in `module.functions` or a bodyless native member in
/// `module.library_bindings`); sorted by class name.
#[must_use]
pub fn resolve_dispatch_targets<'a>(
    module: &'a Module,
    static_type: &str,
    method: &str,
) -> Vec<(&'a str, DispatchTarget<'a>)> {
    let model = &module.class_model;
    module
        .field_layouts
        .keys()
        .chain(model.bases.keys())
        .chain(model.interfaces.keys())
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|class| *class == static_type || model.is_upcast(class, static_type))
        .filter_map(|class| {
            if let Some(target) = resolve_method(module, class, method) {
                return Some((class, DispatchTarget::Body(target)));
            }
            let (module_id, member) = resolve_native_method(module, class, method)?;
            Some((
                class,
                DispatchTarget::Native {
                    module: module_id,
                    member,
                },
            ))
        })
        .collect()
}

/// Resolves a bodyless native method for a library class (`#<id>.ClassName`).
fn resolve_native_method(module: &Module, class: &str, method: &str) -> Option<(ModuleId, String)> {
    let rest = class.strip_prefix(crate::names::MODULE_PREFIX)?;
    let (id_text, class_name) = rest.split_once('.')?;
    let module_id = ModuleId(id_text.parse().ok()?);
    let table = module.library_bindings.get(&module_id)?;
    let member = format!("{class_name}.{method}");
    matches!(table.member(&member), Some(MemberBinding::Native(_))).then_some((module_id, member))
}

/// Every class a receiver of static type `static_type` (a class or an
/// interface) can have at run time, paired with the BN function `method`
/// resolves to for it; sorted by class name. Classes with no BN body (an
/// interface itself, or a native-only member) are left out.
#[must_use]
pub fn dispatch_targets<'a>(
    module: &'a Module,
    static_type: &str,
    method: &str,
) -> Vec<(&'a str, &'a str)> {
    resolve_dispatch_targets(module, static_type, method)
        .into_iter()
        .filter_map(|(class, target)| match target {
            DispatchTarget::Body(symbol) => Some((class, symbol)),
            DispatchTarget::Native { .. } => None,
        })
        .collect()
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
