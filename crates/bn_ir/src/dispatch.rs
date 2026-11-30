// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If applicable, see the MPL-2.0 license.

//! Shared dynamic method resolution across compiler, interpreter, and backends.
//!
//! Evaluates virtual dispatch against the inheritance hierarchy in [`ClassModel`].

use crate::Module;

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
/// interface) can have at run time, paired with the function `method`
/// resolves to for it; sorted by class name. Classes with no implementation
/// (an interface itself) are left out.
#[must_use]
pub fn dispatch_targets<'a>(
    module: &'a Module,
    static_type: &str,
    method: &str,
) -> Vec<(&'a str, &'a str)> {
    module
        .field_layouts
        .keys()
        .filter(|class| {
            class.as_str() == static_type || module.class_model.is_upcast(class, static_type)
        })
        .filter_map(|class| {
            resolve_method(module, class, method).map(|target| (class.as_str(), target))
        })
        .collect()
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
