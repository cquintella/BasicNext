// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The ownership balance rule (proposal `arc-shared-core-0.6.5`, `GC-IR`),
//! checked when a module uses explicit ownership. A value of an ARC kind is
//! *owned* when it carries one strong reference: `Allocate`, a call
//! returning an ARC value, a new STRING (`yields_new_string`), `Retain`,
//! `Take`, and a write's `previous` produce one. Every owned value is
//! consumed exactly once on every path — by `Release`, by an ARC write
//! (which takes the value it stores), or by `RETURN` — and nothing reads it
//! after that. A borrowed value (a `Load`, a field, a parameter) is never
//! consumed. `STOP` ends the process, so values still owned there are not a
//! leak.
//!
//! What is stored inside its place has no count: [`object_storage`] says when a
//! value of it may still be returned.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use bn_types::Type;

#[path = "object_storage.rs"]
mod object_storage;
use object_storage::{ObjectStorage, Reads, declared_structs};

use super::operands::{instruction_defines, instruction_type, instruction_uses};
use crate::ownership::{ModuleOwnership, is_arc_type as canonical_is_arc_type};
use crate::{Diagnostic, Function, Instruction, Module, Terminator, ValueId, invalid_ir};

/// Whether values of `ty` carry a strong reference: delegates to the canonical
/// [`crate::ownership::is_arc_type`] classifier.
pub(super) fn is_arc_type(types: &ArcTypes<'_>, ty: &Type) -> bool {
    canonical_is_arc_type(ty, &types.ownership)
}

/// A phi may carry a STRING buffer. A phi of a class, region, or struct may not.
fn counts_only_string_buffers(types: &ArcTypes<'_>, ty: &Type) -> bool {
    match ty {
        Type::String => true,
        Type::Vector { element, .. } => counts_only_string_buffers(types, element),
        Type::Alternative(members) => members
            .iter()
            .all(|member| !is_arc_type(types, member) || counts_only_string_buffers(types, member)),
        _ => false,
    }
}

/// The module and its canonical ownership lookup table.
#[derive(Debug)]
pub(super) struct ArcTypes<'a> {
    module: &'a Module,
    ownership: ModuleOwnership<'a>,
    /// The names of the declared `STRUCT`s.
    structs: HashSet<&'a str>,
}

impl<'a> ArcTypes<'a> {
    fn new(module: &'a Module) -> Self {
        Self {
            module,
            ownership: ModuleOwnership::new(module),
            structs: declared_structs(module),
        }
    }
}

/// The values an instruction consumes: ARC values (by their own type:
/// storing `NULL` moves no reference) that it releases, stores, or puts in a
/// vector. A store into a weak binding or a weak field consumes nothing.
fn consumed(
    types: &ArcTypes<'_>,
    function: &Function,
    instruction: &Instruction,
    value_types: &HashMap<ValueId, Type>,
) -> Vec<ValueId> {
    let candidates = match instruction {
        Instruction::Store { symbol, .. } if function.weak_symbols.contains(symbol) => {
            return Vec::new();
        }
        Instruction::StoreStatic { target, .. }
            if types.module.static_is_weak(&target.class, &target.field) =>
        {
            return Vec::new();
        }
        Instruction::SetMember { member, .. }
            if member
                .field
                .as_ref()
                .is_some_and(|field| types.module.field_is_weak(field)) =>
        {
            return Vec::new();
        }
        Instruction::SetField { target, .. }
            if target
                .fields
                .as_ref()
                .and_then(|fields| fields.last())
                .is_some_and(|field| types.module.field_is_weak(field)) =>
        {
            return Vec::new();
        }
        Instruction::Vector { values, .. } => values.clone(),
        Instruction::Release { value, .. }
        | Instruction::Copy { source: value, .. }
        | Instruction::Store { value, .. }
        | Instruction::SetIndex { value, .. }
        | Instruction::SetMemberIndex { value, .. }
        | Instruction::SetFieldIndex { value, .. }
        | Instruction::SetStaticIndex { value, .. }
        | Instruction::SetMember { value, .. }
        | Instruction::SetField { value, .. }
        | Instruction::StoreStatic { value, .. } => vec![*value],
        _ => return Vec::new(),
    };
    candidates
        .into_iter()
        .filter(|value| {
            value_types
                .get(value)
                .is_some_and(|ty| is_arc_type(types, ty))
        })
        .collect()
}

/// Whether `instruction` yields a STRING buffer of its own: a concatenation,
/// or `AS STRING` of a value whose type (`source`) is not STRING. Its one
/// reference belongs to the value (2026-10-29: read as borrowed, a store
/// retained it and the first reference leaked). `AS STRING` of a STRING is
/// the same buffer. A backend that folds the result to a constant hands out
/// an immortal literal, which a release leaves alone.
#[must_use]
pub fn yields_new_string(instruction: &Instruction, source: Option<&Type>) -> bool {
    match instruction {
        Instruction::Binary { ty, .. } => matches!(ty, Type::String),
        Instruction::Cast { ty, .. } => {
            matches!(ty, Type::String) && !matches!(source, Some(Type::String))
        }
        _ => false,
    }
}

/// Whether the value an instruction defines is owned.
fn produces_owned(
    types: &ArcTypes<'_>,
    instruction: &Instruction,
    value_types: &HashMap<ValueId, Type>,
) -> bool {
    match instruction {
        // `RELEASE` of a native handle moves it out with `Take` too, owning
        // nothing.
        Instruction::Allocate { ty, .. }
        | Instruction::Call { ty, .. }
        | Instruction::DispatchSubmit { ty, .. }
        | Instruction::DispatchAwait { ty, .. }
        | Instruction::Vector { ty, .. }
        | Instruction::Default { ty, .. }
        | Instruction::Copy { ty, .. }
        | Instruction::Take { ty, .. }
        | Instruction::TakeMember { ty, .. }
        | Instruction::Input { ty, .. } => is_arc_type(types, ty),
        Instruction::Index { object, ty, .. } => {
            is_arc_type(types, ty)
                && value_types
                    .get(object)
                    .is_some_and(|object| matches!(object, Type::HostArgs | Type::String))
        }
        Instruction::Retain { .. } => true,
        Instruction::Binary { .. } | Instruction::Cast { .. } => {
            let source = match instruction {
                Instruction::Cast { value, .. } => value_types.get(value),
                _ => None,
            };
            yields_new_string(instruction, source)
        }
        // The previous content of a place whose type holds no reference is
        // asked for by an assignment to a vector of computed dimensions.
        _ => {
            instruction_type(instruction).is_some_and(|ty| is_arc_type(types, ty))
                && instruction_defines(instruction).is_some()
                && matches!(
                    instruction,
                    Instruction::Store { .. }
                        | Instruction::SetIndex { .. }
                        | Instruction::SetMemberIndex { .. }
                        | Instruction::SetFieldIndex { .. }
                        | Instruction::SetStaticIndex { .. }
                        | Instruction::SetMember { .. }
                        | Instruction::SetField { .. }
                        | Instruction::StoreStatic { .. }
                )
        }
    }
}

/// Which owned values an instruction ends and begins, by the rule this module
/// validates: a backend that leaves a function early releases what is owned
/// there.
#[derive(Debug)]
pub struct OwnedValues<'a> {
    types: ArcTypes<'a>,
}

impl<'a> OwnedValues<'a> {
    #[must_use]
    pub fn new(module: &'a Module) -> Self {
        Self {
            types: ArcTypes::new(module),
        }
    }

    /// The owned values `instruction` consumes.
    #[must_use]
    pub fn consumed(
        &self,
        function: &Function,
        instruction: &Instruction,
        value_types: &HashMap<ValueId, Type>,
    ) -> Vec<ValueId> {
        consumed(&self.types, function, instruction, value_types)
    }

    /// The owned value `instruction` defines, if it defines one.
    #[must_use]
    pub fn produced(
        &self,
        instruction: &Instruction,
        value_types: &HashMap<ValueId, Type>,
    ) -> Option<ValueId> {
        instruction_defines(instruction)
            .filter(|_| produces_owned(&self.types, instruction, value_types))
    }
}

/// Checks every function of `module`.
pub(super) fn validate_ownership(module: &Module) -> Result<(), Diagnostic> {
    let types = ArcTypes::new(module);
    for function in &module.functions {
        validate_function(&types, function)?;
    }
    Ok(())
}

const CONSUMED_VALUE_USE: &str = "an owned value is used after it was consumed";

/// Owned values alive at a program point, by id (ordered, so two states
/// compare deterministically).
type Owned = BTreeSet<u32>;

/// The state on entry to a block: the owned values alive, the values already
/// consumed (none may be read again), and those read from an object.
#[derive(Clone, Default)]
struct State {
    owned: Owned,
    consumed: BTreeSet<u32>,
    reads: Reads,
}

/// The type of every value `function` defines.
#[must_use]
pub fn defined_value_types(function: &Function) -> HashMap<ValueId, Type> {
    let mut value_types = HashMap::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        if let (Some(value), Some(ty)) = (
            instruction_defines(instruction),
            instruction_type(instruction),
        ) {
            value_types.insert(value, ty.clone());
        }
    }
    value_types
}

fn validate_function(types: &ArcTypes<'_>, function: &Function) -> Result<(), Diagnostic> {
    let value_types = defined_value_types(function);
    let storage = ObjectStorage::new(&types.structs, function, &value_types);
    // The first block of an id, as a scan would find it (ids are checked
    // dense later, by `validate`).
    let mut positions: HashMap<u32, usize> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        positions.entry(block.id.0).or_insert(index);
    }
    let index_of = |id: u32| positions.get(&id).copied();
    let mut entry_state: HashMap<usize, State> = HashMap::new();
    let entry = index_of(function.entry.0)
        .ok_or_else(|| invalid_ir("entry block is missing", function.span))?;
    entry_state.insert(entry, State::default());
    // Revisit successors when a join learns about another consumed value.
    let mut pending = VecDeque::from([entry]);
    while let Some(index) = pending.pop_front() {
        let block = &function.blocks[index];
        let State {
            mut owned,
            consumed: consumed_values,
            reads,
        } = check_instructions(
            types,
            &storage,
            function,
            &block.instructions,
            &value_types,
            entry_state[&index].clone(),
        )?;
        check_terminator_use(&block.terminator, &consumed_values, function)?;
        match &block.terminator {
            Terminator::Return { value } => {
                if value.is_some_and(|value| reads.has_ended(value)) {
                    return Err(invalid_ir(
                        bn_catalog::text("frontend", "ir.returned_storage_ended"),
                        function.span,
                    ));
                }
                if let Some(value) = value
                    && value_types
                        .get(value)
                        .is_some_and(|ty| is_arc_type(types, ty))
                    && !owned.remove(&value.0)
                {
                    return Err(invalid_ir(
                        "a returned ARC value must be owned (retain a borrowed value first)",
                        function.span,
                    ));
                }
                if !owned.is_empty() {
                    return Err(invalid_ir(
                        "an owned value is never consumed on a path that returns",
                        function.span,
                    ));
                }
            }
            Terminator::Stop { .. } => {}
            Terminator::Jump { target } => {
                let state = State {
                    owned,
                    consumed: consumed_values,
                    reads,
                };
                merge(
                    &mut entry_state,
                    &mut pending,
                    index_of(target.0),
                    &state,
                    function,
                )?;
            }
            Terminator::Branch {
                then_block,
                else_block,
                ..
            } => {
                let state = State {
                    owned,
                    consumed: consumed_values,
                    reads,
                };
                merge(
                    &mut entry_state,
                    &mut pending,
                    index_of(then_block.0),
                    &state,
                    function,
                )?;
                merge(
                    &mut entry_state,
                    &mut pending,
                    index_of(else_block.0),
                    &state,
                    function,
                )?;
            }
        }
    }
    Ok(())
}

fn check_terminator_use(
    terminator: &Terminator,
    consumed_values: &BTreeSet<u32>,
    function: &Function,
) -> Result<(), Diagnostic> {
    let operand = match terminator {
        Terminator::Return { value } => *value,
        Terminator::Stop { code } => Some(*code),
        Terminator::Branch { condition, .. } => Some(*condition),
        Terminator::Jump { .. } => None,
    };
    if operand.is_some_and(|value| consumed_values.contains(&value.0)) {
        return Err(invalid_ir(CONSUMED_VALUE_USE, function.span));
    }
    Ok(())
}

/// Whether `instruction` is a store into a weak target that illegally requests
/// a `previous` owned value.
fn weak_store_captures_previous(
    types: &ArcTypes<'_>,
    function: &Function,
    instruction: &Instruction,
) -> bool {
    match instruction {
        Instruction::Store {
            symbol,
            previous: Some(_),
            ..
        } => function.weak_symbols.contains(symbol),
        Instruction::StoreStatic {
            target,
            previous: Some(_),
            ..
        } => types.module.static_is_weak(&target.class, &target.field),
        Instruction::SetMember {
            member,
            previous: Some(_),
            ..
        } => member
            .field
            .as_ref()
            .is_some_and(|field| types.module.field_is_weak(field)),
        Instruction::SetField {
            target,
            previous: Some(_),
            ..
        } => target
            .fields
            .as_ref()
            .and_then(|fields| fields.last())
            .is_some_and(|field| types.module.field_is_weak(field)),
        _ => false,
    }
}

/// Applies one block's instructions to the ownership `state`.
fn check_instructions(
    types: &ArcTypes<'_>,
    storage: &ObjectStorage,
    function: &Function,
    instructions: &[Instruction],
    value_types: &HashMap<ValueId, Type>,
    state: State,
) -> Result<State, Diagnostic> {
    let State {
        mut owned,
        consumed: mut consumed_values,
        mut reads,
    } = state;
    for instruction in instructions {
        let span = instruction.span();
        if let Instruction::Phi { ty, .. } = instruction
            && is_arc_type(types, ty)
            && !counts_only_string_buffers(types, ty)
        {
            return Err(invalid_ir(
                "a phi of ARC values is not supported under explicit ownership",
                span,
            ));
        }
        for used in instruction_uses(instruction) {
            if consumed_values.contains(&used.0) {
                return Err(invalid_ir(CONSUMED_VALUE_USE, span));
            }
        }
        if let Instruction::Retain { value, ty, .. } = instruction
            && value_types.get(value).is_some_and(|actual| actual != ty)
        {
            return Err(invalid_ir(
                "retain type must match the retained value",
                span,
            ));
        }
        if weak_store_captures_previous(types, function, instruction) {
            return Err(invalid_ir(
                bn_catalog::text("frontend", "ir.weak_store_previous"),
                span,
            ));
        }
        for value in consumed(types, function, instruction, value_types) {
            if !owned.remove(&value.0) {
                return Err(invalid_ir(
                    "a consumed value must be owned and not yet consumed (retain a borrowed value first)",
                    span,
                ));
            }
            consumed_values.insert(value.0);
        }
        storage.apply(instruction, value_types, &mut reads);
        if let Some(value) = instruction_defines(instruction) {
            // A loop can execute this definition again after its previous
            // iteration's value was consumed.
            consumed_values.remove(&value.0);
            if produces_owned(types, instruction, value_types) {
                owned.insert(value.0);
            }
        }
    }
    Ok(State {
        owned,
        consumed: consumed_values,
        reads,
    })
}

/// Every path into a block must carry the same owned values. A value
/// consumed on any path stays unreadable after the join.
fn merge(
    entry_state: &mut HashMap<usize, State>,
    pending: &mut VecDeque<usize>,
    target: Option<usize>,
    state: &State,
    function: &Function,
) -> Result<(), Diagnostic> {
    let target = target.ok_or_else(|| invalid_ir("branch target is missing", function.span))?;
    match entry_state.get_mut(&target) {
        Some(existing) if existing.owned != state.owned => Err(invalid_ir(
            "paths that join hold different owned values",
            function.span,
        )),
        Some(existing) => {
            let previous_len = existing.consumed.len();
            existing.consumed.extend(state.consumed.iter().copied());
            let reads_grew = existing.reads.join(&state.reads);
            if reads_grew || existing.consumed.len() != previous_len {
                pending.push_back(target);
            }
            Ok(())
        }
        None => {
            entry_state.insert(target, state.clone());
            pending.push_back(target);
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;
