// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Lowering of a call to a polymorphic library form (`Math.MIN(a, b)`):
//! the typed member analysis chose (`#<module>.MIN_INT64`), each scalar
//! operand converted to the member's type.

#![allow(clippy::wildcard_imports)]
use super::*;

use crate::semantic::TypedCall;

impl Builder<'_> {
    pub(super) fn typed_call_operands(
        &mut self,
        typed: &TypedCall,
        arguments: &[Expression],
        span: Span,
    ) -> Result<(ValueId, Vec<ValueId>), Diagnostic> {
        let callee = self.function_constant(&format!("#{}.{}", typed.module.0, typed.member), span);
        let operands = self.operands(arguments, false)?;
        let mut values = Vec::with_capacity(arguments.len());
        for ((argument, value), target) in arguments.iter().zip(operands).zip(typed.operands.iter())
        {
            let value = match target {
                Some(operand) if expression_type(self.model, argument)? != *operand => {
                    let destination = self.value();
                    self.emit(Instruction::Cast {
                        destination,
                        value,
                        ty: operand.clone(),
                        span: argument.span,
                    });
                    destination
                }
                _ => value,
            };
            values.push(value);
        }
        Ok((callee, values))
    }
}
