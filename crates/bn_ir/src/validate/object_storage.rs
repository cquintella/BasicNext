// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The values that a function reads from the storage of an object.
//!
//! A vector or a `STRUCT` is stored inside its place, with no count of its own.
//! Read from a field or a `STATIC`, it is that storage until a `Copy`: the
//! release of an object frees the fields of the object, and its `DESTRUCTOR`
//! may give a `STATIC` another content. A `Retain` counts the references in the
//! elements, never the storage that holds them.

use std::collections::{BTreeSet, HashMap, HashSet};

use bn_types::Type;

use super::instruction_defines;
use crate::ownership::may_hold_object;
use crate::{Function, FunctionKind, Instruction, Module, ValueId};

/// The qualified names of the declared `STRUCT`s: each has a default function.
pub(super) fn declared_structs(module: &Module) -> HashSet<&str> {
    module
        .functions
        .iter()
        .filter(|function| function.kind == FunctionKind::Default)
        .filter_map(|function| function.owner.as_deref())
        .collect()
}

/// The values of a function that are storage of an object, or of a `STATIC`.
#[derive(Debug)]
pub(super) struct ObjectStorage {
    values: HashSet<ValueId>,
}

/// What a path did with those values.
#[derive(Clone, Debug, Default)]
pub(super) struct Reads {
    /// Read, with no object released since.
    current: BTreeSet<u32>,
    /// Read before the release of an object.
    ended: BTreeSet<u32>,
}

impl ObjectStorage {
    pub(super) fn new(
        structs: &HashSet<&str>,
        function: &Function,
        value_types: &HashMap<ValueId, Type>,
    ) -> Self {
        let mut storage = Self {
            values: HashSet::new(),
        };
        // A phi may come before the values it joins.
        loop {
            let known = storage.values.len();
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                if let Some(value) = instruction_defines(instruction)
                    && value_types
                        .get(&value)
                        .is_some_and(|ty| is_inline(structs, ty))
                    && storage.is_read_by(structs, instruction, value_types)
                {
                    storage.values.insert(value);
                }
            }
            if storage.values.len() == known {
                return storage;
            }
        }
    }

    /// Whether what `instruction` defines is storage of an object.
    fn is_read_by(
        &self,
        structs: &HashSet<&str>,
        instruction: &Instruction,
        value_types: &HashMap<ValueId, Type>,
    ) -> bool {
        match instruction {
            Instruction::LoadStatic { .. } => true,
            Instruction::Member { object, .. } => {
                self.values.contains(object)
                    || value_types
                        .get(object)
                        .is_some_and(|ty| !is_inline(structs, ty))
            }
            Instruction::Index { object, .. } => self.values.contains(object),
            Instruction::Retain { value, .. } => self.values.contains(value),
            Instruction::Phi { incoming, .. } => incoming
                .iter()
                .any(|(_, value)| self.values.contains(value)),
            _ => false,
        }
    }

    /// Applies `instruction` to what its path did before.
    pub(super) fn apply(
        &self,
        instruction: &Instruction,
        value_types: &HashMap<ValueId, Type>,
        reads: &mut Reads,
    ) {
        if let Instruction::Release { value, .. } = instruction
            && value_types.get(value).is_some_and(may_hold_object)
        {
            reads.ended.append(&mut reads.current);
        }
        if let Some(value) = instruction_defines(instruction)
            && self.values.contains(&value)
        {
            let of_ended = match instruction {
                Instruction::Member { object: source, .. }
                | Instruction::Index { object: source, .. }
                | Instruction::Retain { value: source, .. } => reads.has_ended(*source),
                Instruction::Phi { incoming, .. } => {
                    incoming.iter().any(|(_, source)| reads.has_ended(*source))
                }
                _ => false,
            };
            if of_ended {
                reads.ended.insert(value.0);
            } else {
                // A loop reads the place again.
                reads.ended.remove(&value.0);
                reads.current.insert(value.0);
            }
        }
    }
}

impl Reads {
    /// Whether an object was released after `value` was read from one.
    pub(super) fn has_ended(&self, value: ValueId) -> bool {
        self.ended.contains(&value.0)
    }

    /// Adds what another path did; whether it says something new.
    pub(super) fn join(&mut self, other: &Self) -> bool {
        let known = (self.current.len(), self.ended.len());
        self.current.extend(&other.current);
        self.ended.extend(&other.ended);
        known != (self.current.len(), self.ended.len())
    }
}

/// Whether a value of `ty` is, or may be, stored inside its place.
fn is_inline(structs: &HashSet<&str>, ty: &Type) -> bool {
    match ty {
        Type::Vector { .. } => true,
        Type::Named(name) => structs.contains(name.as_str()),
        Type::ImportedNamed { module: id, name } => {
            structs.contains(format!("#{}.{name}", id.0).as_str())
        }
        Type::Alternative(members) => members.iter().any(|member| is_inline(structs, member)),
        _ => false,
    }
}

#[cfg(test)]
#[path = "object_storage_tests.rs"]
mod tests;
