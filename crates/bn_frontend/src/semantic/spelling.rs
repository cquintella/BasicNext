// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A type spelled as source text in the scope of a graph's root module: an
//! interactive session writes a carried binding's type with it, so the next
//! turn reads the same type (ide-tooling.md, "Interactive sessions").
//! [`super::display`] is diagnostic text (`MODULE#1.Box`, `HOST.Net.Address`)
//! and does not parse back through the import aliases.

use std::collections::HashMap;

use crate::{
    ast::Item,
    module_graph::ModuleGraph,
    types::{ModuleId, Type},
};

/// The aliases the root module imports: each `HOST` path and each module.
struct Scope {
    host: Vec<(String, String)>,
    modules: HashMap<ModuleId, String>,
}

impl Scope {
    fn of(graph: &ModuleGraph) -> Self {
        let mut host = Vec::new();
        let mut modules = HashMap::new();
        if let Some(root) = graph.modules.iter().find(|module| module.id == graph.root) {
            let mut resolved = root.imports.iter();
            for item in &root.program.items {
                let Item::Import { path, alias, .. } = item else {
                    continue;
                };
                if path
                    .first()
                    .is_some_and(|part| part == bn_catalog::text("frontend", "msg.host"))
                {
                    host.push((path.join("."), alias.clone()));
                } else if let Some(module) = resolved.next() {
                    modules.insert(*module, alias.clone());
                }
            }
        }
        // The longest path first, so `HOST.Net` never shortens `HOST.Network`.
        host.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
        Self { host, modules }
    }

    fn named(&self, name: &str) -> String {
        for (path, alias) in &self.host {
            if let Some(rest) = name.strip_prefix(path.as_str())
                && let Some(member) = rest.strip_prefix('.')
            {
                return format!("{alias}.{member}");
            }
        }
        name.to_owned()
    }

    /// `ty` with each imported name replaced by its alias spelling; the
    /// structure (alternatives, functions, vectors, pointers) is kept, so
    /// [`super::display`] writes it in source syntax.
    fn rename(&self, ty: &Type) -> Type {
        match ty {
            Type::Named(name) => Type::Named(self.named(name)),
            Type::TypeName(name) => Type::TypeName(self.named(name)),
            Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
                self.modules.get(module).map_or_else(
                    || ty.clone(),
                    |alias| Type::Named(format!("{alias}.{name}")),
                )
            }
            Type::Alternative(alternatives) => {
                Type::Alternative(alternatives.iter().map(|item| self.rename(item)).collect())
            }
            Type::Function {
                parameters,
                return_type,
            } => Type::Function {
                parameters: parameters.iter().map(|item| self.rename(item)).collect(),
                return_type: Box::new(self.rename(return_type)),
            },
            Type::Vector {
                element,
                dimensions,
            } => Type::Vector {
                element: Box::new(self.rename(element)),
                dimensions: dimensions.clone(),
            },
            Type::Pointer { element, length } => Type::Pointer {
                element: Box::new(self.rename(element)),
                length: *length,
            },
            _ => ty.clone(),
        }
    }
}

/// `ty` as the root module of `graph` would write it in a `LET ... AS`.
#[must_use]
pub fn source_type_text(ty: &Type, graph: &ModuleGraph) -> String {
    super::display(&Scope::of(graph).rename(ty))
}

/// As [`source_type_text`] for a local whose vectors of computed dimensions
/// were declared with `evaluated`, in the order of its type: a later turn
/// declares it again with the same lengths. Each is written as a sum, `2 + 0`,
/// because `T[2]` is another type than one whose length is computed (0.7.md,
/// "Vectors"). `None` when `ty` has no such vector.
#[must_use]
pub fn carried_type_text(
    ty: &Type,
    graph: &ModuleGraph,
    evaluated: &[Vec<usize>],
) -> Option<String> {
    let members = match ty {
        Type::Alternative(members) => members.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut evaluated = evaluated.iter();
    let mut carried = false;
    let texts: Option<Vec<String>> = members
        .iter()
        .map(|member| {
            let Type::Vector {
                element,
                dimensions,
            } = member
            else {
                return Some(source_type_text(member, graph));
            };
            if !dimensions.contains(&bn_types::RUNTIME_DIMENSION) {
                return Some(source_type_text(member, graph));
            }
            carried = true;
            let mut text = source_type_text(element, graph);
            for (written, length) in dimensions.iter().zip(evaluated.next()?) {
                text.push('[');
                text.push_str(&length.to_string());
                if *written == bn_types::RUNTIME_DIMENSION {
                    text.push_str(" + 0");
                }
                text.push(']');
            }
            Some(text)
        })
        .collect();
    texts.filter(|_| carried).map(|texts| texts.join(" OR "))
}
