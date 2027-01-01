// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Which vector of an alternative a value is (0.7.md, "Testing a vector").
//!
//! The static type of a vector decides the member that it is stored as, and its
//! elements do not show that type. This pass states the choice wherever a
//! value goes into an alternative whose vectors its elements do not tell apart,
//! so that no producer of IR repeats the rule.

use crate::names::SUPER_PREFIX;
use crate::{
    BinaryOp, ClassModel, Constant, Function, Instruction, Module, Terminator, Type, ValueId,
    defined_value_types, validate::instruction_type,
};
use bn_types::alternatives::{compared_members, has_same_element_vectors, options};
use std::collections::HashMap;

/// States the member held before each use that stores, passes, returns or
/// compares a value as such an alternative. Marks of an earlier run are replaced.
pub(crate) fn state_held_members(module: &mut Module) {
    let takers = Takers::of(module);
    for function in &mut module.functions {
        let states_any = function.blocks.iter().any(|block| {
            block
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::HoldMember { .. }))
        });
        if states_any {
            for block in &mut function.blocks {
                block
                    .instructions
                    .retain(|instruction| !matches!(instruction, Instruction::HoldMember { .. }));
            }
        }
        let returns = tells_apart(&function.return_type);
        let callees = takers.callees(function);
        let needs_any = returns
            || !callees.is_empty()
            || function
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(may_choose);
        if !needs_any {
            continue;
        }
        let types = defined_value_types(function);
        for block in &mut function.blocks {
            let mut stated = Vec::with_capacity(block.instructions.len());
            for instruction in std::mem::take(&mut block.instructions) {
                let span = instruction.span();
                for (value, to) in choices(&instruction, &types, &callees) {
                    stated.extend(hold(value, &types, to, span));
                }
                stated.push(instruction);
            }
            if returns && let Terminator::Return { value: Some(value) } = &block.terminator {
                let span = stated.last().map_or(function.span, Instruction::span);
                stated.extend(hold(*value, &types, &function.return_type, span));
            }
            block.instructions = stated;
        }
    }
}

/// The functions with a parameter of such an alternative, by which a call of a
/// constructor or a method, whose callee has no type in the IR, finds it.
struct Takers {
    functions: HashMap<String, Vec<Type>>,
    classes: ClassModel,
}

impl Takers {
    fn of(module: &Module) -> Self {
        let functions: HashMap<_, _> = module
            .functions
            .iter()
            .map(|function| {
                let types = function.parameters.iter().map(|one| one.ty.clone());
                (function.name.clone(), types.collect::<Vec<_>>())
            })
            .filter(|(_, parameters)| parameters.iter().any(tells_apart))
            .collect();
        let classes = if functions.is_empty() {
            ClassModel::default()
        } else {
            module.class_model.clone()
        };
        Self { functions, classes }
    }

    /// The parameters of each such function that `function` names.
    fn callees(&self, function: &Function) -> HashMap<ValueId, Vec<Type>> {
        if self.functions.is_empty() {
            return HashMap::new();
        }
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter_map(|instruction| match instruction {
                Instruction::Constant {
                    destination,
                    value: Constant::Function(name),
                    ..
                } => Some((*destination, self.parameters(name)?.clone())),
                _ => None,
            })
            .collect()
    }

    /// The parameters of `name`, or of a method that it may run: one inherited, or
    /// one of a class that implements the interface. Each has the same signature.
    fn parameters(&self, name: &str) -> Option<&Vec<Type>> {
        let name = name.strip_prefix(SUPER_PREFIX).unwrap_or(name);
        if let Some(parameters) = self.functions.get(name) {
            return Some(parameters);
        }
        let (class, method) = name.rsplit_once('.')?;
        self.functions.iter().find_map(|(candidate, parameters)| {
            let (owner, other) = candidate.rsplit_once('.')?;
            (method == other
                && (self.classes.is_upcast(owner, class) || self.classes.is_upcast(class, owner)))
            .then_some(parameters)
        })
    }
}

fn hold(
    value: ValueId,
    types: &HashMap<ValueId, Type>,
    to: &Type,
    span: crate::Span,
) -> Option<Instruction> {
    let from = types.get(&value)?;
    options(from)
        .iter()
        .any(|option| matches!(option, Type::Vector { .. }))
        .then(|| Instruction::HoldMember {
            value,
            from: Box::new(from.clone()),
            to: Box::new(to.clone()),
            span,
        })
}

/// Whether `ty` is an alternative with vectors that their elements do not tell
/// apart.
fn tells_apart(ty: &Type) -> bool {
    matches!(ty, Type::Alternative(members) if has_same_element_vectors(members))
}

/// Whether `instruction` may have `choices`, before the types of values are
/// known.
fn may_choose(instruction: &Instruction) -> bool {
    if let Some(Type::Function { parameters, .. }) = instruction_type(instruction)
        && parameters.iter().any(tells_apart)
    {
        return true;
    }
    match instruction {
        Instruction::Binary { operator, .. } => is_member_comparison(*operator),
        Instruction::CheckDimensions { members, .. } => members.is_some(),
        _ => stored(instruction).is_some_and(|(_, ty)| tells_apart(ty)),
    }
}

const fn is_member_comparison(operator: BinaryOp) -> bool {
    matches!(operator, BinaryOp::MemberEqual | BinaryOp::MemberNotEqual)
}

/// The value that `instruction` stores, and the type of the place.
fn stored(instruction: &Instruction) -> Option<(ValueId, &Type)> {
    match instruction {
        Instruction::Copy { source, ty, .. } => Some((*source, ty)),
        Instruction::Store { value, ty, .. }
        | Instruction::SetMember { value, ty, .. }
        | Instruction::SetField { value, ty, .. }
        | Instruction::StoreStatic { value, ty, .. }
        | Instruction::SetIndex { value, ty, .. }
        | Instruction::SetMemberIndex { value, ty, .. }
        | Instruction::SetFieldIndex { value, ty, .. }
        | Instruction::SetStaticIndex { value, ty, .. } => Some((*value, ty)),
        _ => None,
    }
}

/// The operands of `instruction` that it takes as an alternative, each with the
/// type of that alternative.
fn choices<'a>(
    instruction: &'a Instruction,
    types: &'a HashMap<ValueId, Type>,
    callees: &'a HashMap<ValueId, Vec<Type>>,
) -> Vec<(ValueId, &'a Type)> {
    let arguments_of = |callee: &ValueId, arguments: &[ValueId]| {
        let parameters = match types.get(callee) {
            Some(Type::Function { parameters, .. }) => Some(parameters),
            _ => callees.get(callee),
        };
        // A receiver comes first, and a function may not declare it.
        (arguments.iter().rev().copied())
            .zip(parameters.into_iter().flatten().rev())
            .filter(|(_, parameter)| tells_apart(parameter))
            .collect()
    };
    match instruction {
        Instruction::Call {
            callee, arguments, ..
        } => arguments_of(callee, arguments),
        Instruction::DispatchSubmit {
            task, arguments, ..
        } => arguments_of(task, arguments),
        // The elements tell which of these members a value is.
        Instruction::CheckDimensions {
            vector,
            members: Some(_),
            ..
        } => types
            .get(vector)
            .filter(|ty| matches!(ty, Type::Alternative(_)) && !tells_apart(ty))
            .map(|ty| (*vector, ty))
            .into_iter()
            .collect(),
        // Both sides are compared as members of one alternative.
        Instruction::Binary {
            operator,
            left,
            right,
            ..
        } if is_member_comparison(*operator) => {
            let (Some(left_type), Some(right_type)) = (types.get(left), types.get(right)) else {
                return Vec::new();
            };
            let Some(members) = compared_members(left_type, right_type) else {
                return Vec::new();
            };
            let common = if matches!(left_type, Type::Alternative(own) if own == members) {
                left_type
            } else {
                right_type
            };
            vec![(*left, common), (*right, common)]
        }
        _ => stored(instruction)
            .filter(|(_, ty)| tells_apart(ty))
            .into_iter()
            .collect(),
    }
}

#[cfg(test)]
#[path = "held_members_tests.rs"]
mod tests;
