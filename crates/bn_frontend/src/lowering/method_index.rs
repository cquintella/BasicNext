// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The lowered names of every method of a module graph (`Class.Method`,
//! `Class.$fields`, ...), and the owners those names have: an owner is
//! found by a lookup, not by a scan of every method on each member access.

use std::collections::{BTreeSet, HashSet};

use super::class_method_name;
use super::program_lowering::{INIT_RUNS_CODE, static_initializer_runs_code};
use crate::ast::{DeclarationKind, Item, Program, Statement};

/// How the lowered name of every `DESTRUCTOR` ends.
const DESTRUCTOR_SUFFIX: &str = ".DESTRUCTOR";

/// The method names of a module graph and their owners.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct MethodIndex {
    names: HashSet<String>,
    /// Every text that a name continues with a `.` (`A` and `A.B` for
    /// `A.B.Run`).
    owners: HashSet<String>,
    /// Whether a class of the graph declares or inherits a `DESTRUCTOR`.
    destructors: bool,
}

impl MethodIndex {
    pub(crate) fn new(names: HashSet<String>) -> Self {
        let mut index = Self::default();
        index.extend(names);
        index
    }

    pub(crate) fn extend(&mut self, names: HashSet<String>) {
        // Sets either way: the order only keeps the walk deterministic.
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort_unstable();
        for name in names {
            self.destructors |= name.ends_with(DESTRUCTOR_SUFFIX);
            for (position, _) in name.match_indices('.') {
                self.owners.insert(name[..position].to_string());
            }
            self.names.insert(name);
        }
    }

    /// Whether `name` is a lowered method name.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Whether a release may run code of the program.
    pub(crate) const fn has_destructors(&self) -> bool {
        self.destructors
    }

    /// Whether some method name is `owner` followed by a `.`.
    pub(crate) fn owns(&self, owner: &str) -> bool {
        self.owners.contains(owner)
    }

    /// Whether `owner.field` is a declared instance data field.
    pub(crate) fn is_field(&self, owner: &str, field: &str) -> bool {
        self.names.contains(&format!("{owner}.{field}.$field"))
    }

    /// Whether `owner.field` is a declared `STATIC` data field.
    pub(crate) fn is_static_field(&self, owner: &str, field: &str) -> bool {
        self.names
            .contains(&format!("{owner}.{field}.$static_field"))
    }
}

fn collect_declaration_fields(
    prefix: &str,
    owner: &str,
    statements: &[Statement],
    names: &mut HashSet<String>,
) {
    for statement in statements {
        let Statement::Binding {
            name: field,
            type_ref,
            is_static,
            ..
        } = statement
        else {
            continue;
        };
        let suffix = if *is_static {
            "$static_field"
        } else {
            "$field"
        };
        names.insert(format!("{prefix}{owner}.{field}.{suffix}"));
        if type_ref
            .alternatives
            .first()
            .is_some_and(|atom| atom.name == "WEAK")
        {
            names.insert(format!("{prefix}{owner}.{field}.$weak"));
        }
    }
}

fn collect_class_methods(
    prefix: &str,
    name: &str,
    has_base: bool,
    statements: &[Statement],
    names: &mut HashSet<String>,
) {
    for statement in statements {
        if let Statement::MemberFunction { name: method, .. } = statement {
            names.insert(format!("{prefix}{name}.{method}"));
        }
    }
    names.insert(format!("{prefix}{name}.$init"));
    if statements.iter().any(static_initializer_runs_code) {
        names.insert(format!("{prefix}{name}{INIT_RUNS_CODE}"));
    }
    names.insert(format!("{prefix}{name}.$fields"));
    names.insert(format!("{prefix}{name}.$release"));
    if has_base
        && !statements.iter().any(|statement| {
            matches!(statement, Statement::MemberFunction { name, body: None, .. } if name == "CONSTRUCTOR")
        })
    {
        names.insert(format!("{prefix}{name}.CONSTRUCTOR"));
    }
}

fn propagate_inherited_destructors(program: &Program, prefix: &str, names: &mut HashSet<String>) {
    loop {
        let mut changed = false;
        for item in &program.items {
            let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                base_class: Some(base),
                ..
            } = item
            else {
                continue;
            };
            let Some(base) = base.alternatives.first() else {
                continue;
            };
            let base_destructor = class_method_name(prefix, &base.name, "DESTRUCTOR");
            if names.contains(&base_destructor) {
                changed |= names.insert(class_method_name(prefix, name, "DESTRUCTOR"));
            }
        }
        if !changed {
            break;
        }
    }
}

pub(crate) fn collect_methods(program: &Program, prefix: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &program.items {
        let Item::Declaration {
            kind,
            name,
            base_class,
            statements,
            ..
        } = item
        else {
            continue;
        };
        if matches!(kind, DeclarationKind::Class | DeclarationKind::Struct) {
            collect_declaration_fields(prefix, name, statements, &mut names);
        }
        match kind {
            DeclarationKind::Class => {
                collect_class_methods(prefix, name, base_class.is_some(), statements, &mut names);
            }
            DeclarationKind::Struct => {
                names.insert(format!("{prefix}{name}.$default"));
            }
            DeclarationKind::Function => {
                names.insert(format!("{prefix}{name}"));
            }
            // A value of an interface type holds an object.
            DeclarationKind::Interface => {
                names.insert(format!("{prefix}{name}.$interface"));
            }
        }
    }
    propagate_inherited_destructors(program, prefix, &mut names);
    names
}

pub(crate) fn collect_weak_statics(program: &Program, prefix: &str) -> BTreeSet<(String, String)> {
    let mut fields = BTreeSet::new();
    for item in &program.items {
        let Item::Declaration {
            kind: DeclarationKind::Class,
            name,
            statements,
            ..
        } = item
        else {
            continue;
        };
        for statement in statements {
            if let Statement::Binding {
                name: field,
                type_ref,
                is_static: true,
                ..
            } = statement
                && type_ref
                    .alternatives
                    .first()
                    .is_some_and(|atom| atom.name == "WEAK")
            {
                fields.insert((format!("{prefix}{name}"), field.clone()));
            }
        }
    }
    fields
}
