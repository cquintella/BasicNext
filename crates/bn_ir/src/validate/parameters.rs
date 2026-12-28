// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A read of a parameter agrees with its declared type, and a write has it.

use bn_types::Type;

use crate::{Diagnostic, Function, Instruction, Module, invalid_ir};

pub(super) fn validate_parameters(module: &Module) -> Result<(), Diagnostic> {
    module.functions.iter().try_for_each(validate_function)
}

fn validate_function(function: &Function) -> Result<(), Diagnostic> {
    let instructions = function.blocks.iter().flat_map(|block| &block.instructions);
    for instruction in instructions {
        let (symbol, ty, span, reads) = match instruction {
            Instruction::Load {
                symbol, ty, span, ..
            }
            | Instruction::Take {
                symbol, ty, span, ..
            } => (symbol, ty, span, true),
            Instruction::Store {
                symbol, ty, span, ..
            } => (symbol, ty, span, false),
            _ => continue,
        };
        let parameters = &function.parameters;
        if let Some(parameter) = parameters.iter().find(|one| one.symbol == *symbol)
            && !(parameter.ty == *ty || reads && reads_as(&parameter.ty, ty))
        {
            return Err(invalid_ir(
                bn_catalog::text("frontend", "ir.parameter_type"),
                *span,
            ));
        }
    }
    Ok(())
}

/// Whether a parameter declared `declared` may be read as `ty`, another type: some
/// of its alternatives or, for a class, one a test found.
fn reads_as(declared: &Type, ty: &Type) -> bool {
    let is_object = |ty: &Type| matches!(ty, Type::Named(_) | Type::ImportedNamed { .. });
    let one = |ty: &Type| match declared {
        Type::Alternative(members) => {
            members.contains(ty) || (is_object(ty) && members.iter().any(is_object))
        }
        _ => is_object(declared) && is_object(ty),
    };
    match ty {
        Type::Alternative(members) => members.iter().all(one),
        _ => one(ty),
    }
}

#[cfg(test)]
#[path = "parameters_tests.rs"]
mod tests;
