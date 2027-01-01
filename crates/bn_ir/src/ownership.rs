// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Canonical ownership classification shared across lowering, IR validation,
//! and native emission.

use std::collections::HashSet;

use bn_types::Type;

use crate::{FunctionKind, Module, ModuleId};

/// Ownership category of a Basic Next type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnershipKind {
    /// Scalars and uncounted native values.
    None,
    /// Refcounted UTF-8 `STRING` buffer.
    String,
    /// Refcounted `POINTER TO T` region.
    Pointer,
    /// Built-in counted `HOST` handle (`FS.File`, `Exec.Result`, `HOST.Net.*`).
    CountedHostHandle,
    /// Built-in `Error` record.
    Error,
    /// Built-in `Task` handle.
    Task,
    /// Library class counted by its module's `.binding` descriptor (`handle`).
    LibraryHandle,
    /// Program-declared `CLASS`, `INTERFACE`, or `STRUCT`.
    DeclaredType,
    /// Vector whose element type carries ownership.
    Vector,
    /// Alternative with at least one member carrying ownership.
    Alternative,
}

/// Lookup hooks needed to classify a type's ownership before or after `Module`
/// construction.
pub trait OwnershipContext {
    /// Whether `name` is a declared `CLASS`, `INTERFACE`, or `STRUCT`.
    fn is_declared_type(&self, name: &str) -> bool;

    /// Whether `(module, name)` is a counted library handle in that specific
    /// module's `.binding` table.
    fn is_library_handle(&self, module: ModuleId, name: &str) -> bool;

    /// Whether `module` is a natively implemented standard library module.
    fn is_standard_library_module(&self, module: ModuleId) -> bool;
}

/// Parses a `#<id>.<Class>` qualified name into `(ModuleId, &str)`.
#[must_use]
pub fn parse_qualified_module_name(name: &str) -> Option<(ModuleId, &str)> {
    let (id_text, class) = name.strip_prefix('#')?.split_once('.')?;
    let id = id_text.parse::<u32>().ok()?;
    Some((ModuleId(id), class))
}

/// Returns whether `name` is a counted library handle in `module`, using only
/// the qualified module's binding table (never scanning unrelated libraries).
#[must_use]
pub fn is_qualified_library_handle(module: &Module, id: ModuleId, name: &str) -> bool {
    module
        .library_bindings
        .get(&id)
        .is_some_and(|table| table.handle(name).is_some())
}

/// Classifies `ty` into its canonical [`OwnershipKind`].
#[must_use]
pub fn classify(ty: &Type, ctx: &impl OwnershipContext) -> OwnershipKind {
    match ty {
        Type::String => OwnershipKind::String,
        Type::Pointer { .. } => OwnershipKind::Pointer,
        Type::Named(name) if name == "Error" => OwnershipKind::Error,
        Type::Named(name) if name == "Task" => OwnershipKind::Task,
        Type::Named(name) if crate::names::is_counted_host_handle(name) => {
            OwnershipKind::CountedHostHandle
        }
        Type::Named(name) => {
            if let Some((module_id, class)) = parse_qualified_module_name(name)
                && ctx.is_library_handle(module_id, class)
            {
                return OwnershipKind::LibraryHandle;
            }
            if ctx.is_declared_type(name) {
                OwnershipKind::DeclaredType
            } else {
                OwnershipKind::None
            }
        }
        Type::ImportedNamed { module, name } => {
            let id = ModuleId::from(*module);
            if ctx.is_library_handle(id, name) {
                return OwnershipKind::LibraryHandle;
            }
            let qualified = format!("#{}.{name}", id.0);
            if ctx.is_declared_type(&qualified) {
                return OwnershipKind::DeclaredType;
            }
            if ctx.is_standard_library_module(id) {
                return OwnershipKind::None;
            }
            OwnershipKind::None
        }
        Type::Vector { element, .. } => {
            if is_arc_type(element, ctx) {
                OwnershipKind::Vector
            } else {
                OwnershipKind::None
            }
        }
        Type::Alternative(members) => {
            if members.iter().any(|member| is_arc_type(member, ctx)) {
                OwnershipKind::Alternative
            } else {
                OwnershipKind::None
            }
        }
        _ => OwnershipKind::None,
    }
}

/// Whether a counted value of `ty` is an object or may hold one: not a
/// `STRING`, an `Error`, a `Task`, or a `HOST` handle.
#[must_use]
pub fn may_hold_object(ty: &Type) -> bool {
    match ty {
        Type::String => false,
        Type::Named(name) => {
            name != "Error" && name != "Task" && !crate::names::is_counted_host_handle(name)
        }
        Type::Vector { element, .. } => may_hold_object(element),
        Type::Alternative(members) => members.iter().any(may_hold_object),
        _ => true,
    }
}

/// Whether values of `ty` carry strong references under explicit ownership.
#[must_use]
pub fn is_arc_type(ty: &Type, ctx: &impl OwnershipContext) -> bool {
    classify(ty, ctx) != OwnershipKind::None
}

/// [`OwnershipContext`] backed by a lowered [`Module`].
#[derive(Debug)]
pub struct ModuleOwnership<'a> {
    module: &'a Module,
    declared: HashSet<&'a str>,
}

impl<'a> ModuleOwnership<'a> {
    #[must_use]
    pub fn new(module: &'a Module) -> Self {
        let mut declared: HashSet<&'a str> = module.interfaces.iter().map(String::as_str).collect();
        declared.extend(
            module
                .functions
                .iter()
                .filter(|function| {
                    matches!(
                        function.kind,
                        FunctionKind::FieldInit | FunctionKind::Default
                    )
                })
                .filter_map(|function| function.owner.as_deref()),
        );
        Self { module, declared }
    }

    #[must_use]
    pub const fn module(&self) -> &'a Module {
        self.module
    }
}

impl OwnershipContext for ModuleOwnership<'_> {
    fn is_declared_type(&self, name: &str) -> bool {
        self.declared.contains(name)
    }

    fn is_library_handle(&self, module: ModuleId, name: &str) -> bool {
        is_qualified_library_handle(self.module, module, name)
    }

    fn is_standard_library_module(&self, module: ModuleId) -> bool {
        self.module.standard_library_of(module).is_some()
    }
}

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;
