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
        Type::ImportedNamed { name, .. } if name == "Error" => OwnershipKind::Error,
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
mod tests {
    use std::collections::HashMap;

    use bn_types::{IntegerType, ModuleId as TypeModuleId, Type};

    use super::*;
    use std::sync::Arc;

    use crate::binding::{BindingTable, HandleBinding};

    #[test]
    fn core_classify_1_qualified_library_lookup_does_not_leak_across_modules() {
        let mut table = BindingTable::default();
        table.handles.insert(
            "Stream".into(),
            HandleBinding::Arc {
                destructor: "lib_stream_destroy".into(),
            },
        );

        let mut library_bindings = HashMap::new();
        library_bindings.insert(ModuleId(2), Arc::new(table));

        let mut library_modules = HashMap::new();
        library_modules.insert(ModuleId(2), "LibA".into());
        library_modules.insert(ModuleId(3), "LibB".into());

        let module = Module {
            library_modules,
            library_bindings,
            ..Module::default()
        };
        let ctx = ModuleOwnership::new(&module);

        assert_eq!(
            classify(
                &Type::ImportedNamed {
                    module: TypeModuleId(2),
                    name: "Stream".into(),
                },
                &ctx
            ),
            OwnershipKind::LibraryHandle
        );
        assert_eq!(
            classify(&Type::Named("#2.Stream".into()), &ctx),
            OwnershipKind::LibraryHandle
        );
        assert_eq!(
            classify(
                &Type::ImportedNamed {
                    module: TypeModuleId(3),
                    name: "Stream".into(),
                },
                &ctx
            ),
            OwnershipKind::None,
            "binding in module #2 must not classify an identically named type in module #3"
        );
        assert_eq!(
            classify(&Type::Named("Stream".into()), &ctx),
            OwnershipKind::None,
            "unadorned local name must not match a foreign library binding"
        );
        assert_eq!(
            classify(&Type::Integer(IntegerType::Int32), &ctx),
            OwnershipKind::None
        );
        assert_eq!(classify(&Type::String, &ctx), OwnershipKind::String);
        assert_eq!(
            classify(
                &Type::Pointer {
                    element: Box::new(Type::Integer(IntegerType::Int32)),
                    length: bn_types::PointerLength::Dynamic,
                },
                &ctx
            ),
            OwnershipKind::Pointer
        );
        assert_eq!(
            classify(&Type::Named("FS.File".into()), &ctx),
            OwnershipKind::CountedHostHandle
        );
    }
}
