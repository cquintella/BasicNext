// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What a call names, resolved once per module. A call's callee is a
//! `Constant::Function` spelling (`Area`, `Shape.Area`, `#3.MEAN`,
//! `@super:Base.Init`, `HOST.Clock.Now`); [`CalleeTable`] turns every
//! spelling the module uses into a [`Callee`] and every (class, method) pair
//! into the function a receiver of that class runs, so a backend never parses
//! a callee name or scans the function list to make a call. Names stay for
//! diagnostics.

use std::collections::HashMap;

use bn_source::Span;

use crate::{Constant, Diagnostic, Instruction, Module, ModuleId, invalid_ir};

use crate::names::{MODULE_PREFIX, SUPER_PREFIX};

/// The index of a function in `Module::functions`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub struct FunctionId(pub u32);

impl FunctionId {
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

/// The target of a direct call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Callee {
    /// A function of the module. `method` is the member name a receiver's
    /// runtime class re-resolves (`Area` of `Shape.Area`); `None` for a free
    /// function and for the lifecycle functions, which never re-dispatch.
    Function {
        id: FunctionId,
        method: Option<String>,
    },
    /// `@super:<function>`: that function, with no dynamic dispatch.
    Super(FunctionId),
    /// A member a standard library's provider serves.
    Library {
        module: ModuleId,
        member: String,
        /// The member's static numeric index in the library's binding descriptor.
        member_id: Option<u16>,
        /// How the library binds the member, from its descriptor;
        /// `None` for a library that ships no descriptor or a member it does
        /// not list.
        binding: Option<crate::binding::MemberBinding>,
    },
    /// A member of a HOST capability.
    Host { capability: String, member: String },
    /// A method of a class or interface the module declares no function for
    /// (`IShape.Area`): only the receiver's runtime class names the target.
    Virtual { method: String },
    /// A language intrinsic or builtin the backend knows by name.
    Builtin,
}

/// Every callee spelling of a module, resolved, and the method table of its
/// classes.
#[derive(Debug, Default)]
pub struct CalleeTable {
    by_name: HashMap<String, Callee>,
    /// Each class's own methods: owner → method → function.
    methods: HashMap<String, HashMap<String, FunctionId>>,
}

impl CalleeTable {
    /// Resolves every `Constant::Function` the module's code holds and builds
    /// the method table of every class with a layout.
    #[must_use]
    pub fn new(module: &Module) -> Self {
        let functions = function_ids(module);
        let mut table = Self::default();
        for function in &module.functions {
            for block in &function.blocks {
                for instruction in &block.instructions {
                    if let Instruction::Constant {
                        value: Constant::Function(name),
                        ..
                    } = instruction
                        && !table.by_name.contains_key(name)
                    {
                        let callee = resolve(module, &functions, name);
                        table.by_name.insert(name.clone(), callee);
                    }
                }
            }
        }
        // In function order: when two names share an owner and method, the
        // first function keeps it on every compile.
        let mut ordered = functions.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|(_, id)| id.index());
        for (name, id) in ordered {
            if !table.by_name.contains_key(name) {
                let callee = resolve(module, &functions, name);
                table.by_name.insert(name.clone(), callee);
            }
            if let Some((owner, method)) = name.rsplit_once('.') {
                table
                    .methods
                    .entry(owner.to_owned())
                    .or_default()
                    .entry(method.to_owned())
                    .or_insert(*id);
            }
        }
        table
    }

    /// The target `name` resolved to, if the module's code names it.
    #[must_use]
    pub fn callee(&self, name: &str) -> Option<&Callee> {
        self.by_name.get(name)
    }

    /// The function a receiver of `class` runs for `method`: the nearest
    /// ancestor's, in `module`'s class model.
    #[must_use]
    pub fn method(&self, module: &Module, class: &str, method: &str) -> Option<FunctionId> {
        module
            .class_model
            .ancestors(class)
            .into_iter()
            .find_map(|ancestor| self.methods.get(ancestor)?.get(method).copied())
    }
}

fn function_ids(module: &Module) -> HashMap<String, FunctionId> {
    module
        .functions
        .iter()
        .enumerate()
        .filter_map(|(index, function)| {
            u32::try_from(index)
                .ok()
                .map(|index| (function.name.clone(), FunctionId(index)))
        })
        .collect()
}

/// One spelling, classified as the backends always have: an exact function
/// of the module first, then the prefixed forms, then a dotted method.
fn resolve(module: &Module, functions: &HashMap<String, FunctionId>, name: &str) -> Callee {
    if let Some(target) = name.strip_prefix(SUPER_PREFIX) {
        return functions
            .get(target)
            .map_or(Callee::Builtin, |id| Callee::Super(*id));
    }
    if let Some(id) = functions.get(name) {
        let method = module.functions.get(id.index()).and_then(|function| {
            let redispatches = matches!(function.kind, crate::FunctionKind::User);
            (redispatches && function.owner.is_some())
                .then(|| name.rsplit('.').next().map(str::to_owned))
                .flatten()
        });
        return Callee::Function { id: *id, method };
    }
    if let Some(rest) = name.strip_prefix(MODULE_PREFIX)
        && let Some((module_id, member)) = rest.split_once('.')
        && let Ok(module_id) = module_id.parse::<u32>()
        && module.standard_library_of(ModuleId(module_id)).is_some()
    {
        // A method of an interface the library declares names no provider
        // member: the receiver's runtime class does (`#2.Divider.Divide`).
        if let Some((owner, method)) = name.rsplit_once('.')
            && module.interfaces.contains(owner)
        {
            return Callee::Virtual {
                method: method.to_owned(),
            };
        }
        let table = module.library_bindings.get(&ModuleId(module_id));
        let binding = table.and_then(|table| table.member(member)).cloned();
        let member_id = table.and_then(|table| table.member_id(member));
        return Callee::Library {
            module: ModuleId(module_id),
            member: member.to_owned(),
            member_id,
            binding,
        };
    }
    if let Some(rest) = name.strip_prefix(bn_catalog::text("modules", "callee.host_prefix"))
        && let Some((capability, member)) = rest.split_once('.')
    {
        return Callee::Host {
            capability: capability.to_owned(),
            member: member.to_owned(),
        };
    }
    // A dotted name with no function: an interface or inherited method, of
    // this module or an imported one (`#2.IShape.Area`).
    if let Some((_, method)) = name.rsplit_once('.') {
        return Callee::Virtual {
            method: method.to_owned(),
        };
    }
    Callee::Builtin
}

/// A module-qualified (`#<id>.`) or `@super:` callee that names nothing is
/// invalid IR: no backend could make the call.
///
/// # Errors
///
/// `INVALID_IR` naming the first unresolved callee.
pub(crate) fn validate_callees(module: &Module) -> Result<(), Diagnostic> {
    let table = CalleeTable::new(module);
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                let Instruction::Constant {
                    value: Constant::Function(name),
                    span,
                    ..
                } = instruction
                else {
                    continue;
                };
                let malformed_module = name.strip_prefix(MODULE_PREFIX).is_some_and(|rest| {
                    rest.split_once('.')
                        .is_none_or(|(id, _)| id.parse::<u32>().is_err())
                });
                let lost_super = name.starts_with(SUPER_PREFIX)
                    && !matches!(table.callee(name), Some(Callee::Super(_)));
                if malformed_module || lost_super {
                    return Err(unresolved(name, *span));
                }
            }
        }
    }
    Ok(())
}

fn unresolved(name: &str, span: Span) -> Diagnostic {
    invalid_ir(
        bn_catalog::fill("modules", "ir.callee_unresolved", &[("name", &name)]),
        span,
    )
}

#[cfg(test)]
#[path = "callee_tests.rs"]
mod tests;
