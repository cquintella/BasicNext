// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The slot of a name that `IS T AS name` declares (0.7.md, "Naming the
//! tested value").
//!
//! The slot is that of a local of the type of the tested value, read as `T`
//! where the test narrows it, as a narrowed local is. The test stores it
//! whatever its answer; each way out of the condition then releases the names
//! that the code there cannot use. A test that a short circuit skipped leaves
//! the slot empty, and an empty slot releases nothing.

#[allow(clippy::wildcard_imports)]
use super::*;
use crate::ast::TestedName;
use crate::tested_names::usable;

impl Builder<'_> {
    /// `subject IS T AS name`: tests the value, then moves it to the slot of
    /// `tested`.
    pub(super) fn named_test(
        &mut self,
        destination: ValueId,
        tested: &TestedName,
        subject: &Expression,
        test: &Expression,
        span: Span,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.expression(subject)?;
        let right = self.type_test(test)?;
        self.emit(Instruction::Binary {
            destination,
            operator: bn_ir::BinaryOp::Is,
            left: value,
            right,
            ty: Type::Boolean,
            span,
        });
        let ty = expression_type(self.model, subject)?;
        let symbol = self.symbol(tested.span)?;
        let mut stored = value;
        let counted = self.is_arc(&ty);
        if holds_computed_vector(&ty) {
            stored = self.checked_copy(value, &ty, &[], None, tested.span);
        } else if counted {
            stored = self.owned_value(value, tested.span);
        }
        if counted {
            self.declare_owner(symbol, ty.clone(), tested.span);
            self.tested.push((symbol, ty.clone(), tested.span));
            self.tested_symbols.insert(symbol);
        }
        self.emit(Instruction::Store {
            previous: None,
            symbol,
            value: stored,
            ty,
            span: tested.span,
        });
        Ok(destination)
    }

    /// Takes the names stored since the last condition or statement ended out
    /// of the scope that owned them.
    pub(super) fn take_tested(&mut self) -> Vec<Owner> {
        let tested = std::mem::take(&mut self.tested);
        if let Some(scope) = self.scopes.last_mut() {
            scope.retain(|(owner, ..)| tested.iter().all(|(symbol, ..)| symbol != owner));
        }
        tested
    }

    /// Where the value of `condition` is `truth`: the innermost scope owns the
    /// names of `tested` the code there can use, and the others end.
    pub(super) fn keep_usable(&mut self, condition: &Expression, truth: bool, tested: &[Owner]) {
        let usable = usable(condition, truth);
        let (kept, ended): (Vec<Owner>, Vec<Owner>) = tested
            .iter()
            .cloned()
            .partition(|(_, _, span)| usable.iter().any(|name| name.span == *span));
        if let Some(scope) = self.scopes.last_mut() {
            scope.extend(kept);
        }
        self.release_tested(ended);
    }

    /// Ends the names of `tested`, the last one first. They stay owned by a
    /// scope meanwhile, for a `DESTRUCTOR` that stops.
    pub(super) fn release_tested(&mut self, tested: Vec<Owner>) {
        if tested.is_empty() {
            return;
        }
        self.scopes.push(tested);
        self.release_scopes(self.scopes.len() - 1);
        self.scopes.pop();
    }
}
