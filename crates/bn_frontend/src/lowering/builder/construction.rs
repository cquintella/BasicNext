// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! An object whose fields wait for their first value (0.7.md, "First value in
//! the constructor"): the class it runs as until then, and the mark that lets
//! its `DESTRUCTOR` run.
//!
//! The mark is a hidden field, `FALSE` in a new object. `$fields` sets it when
//! no field waits, the constructor at the assignment that completes them. A
//! `STOP` before that destroys the object with the mark still `FALSE`.

#[allow(clippy::wildcard_imports)]
use super::*;
use bn_ir::MemberRef;

/// A constructor that gives fields of its class their first value.
pub(in super::super) struct Building {
    class: String,
    base: Option<String>,
    marked: bool,
}

impl Building {
    /// The state of the constructor of `owner`, a class of the module with
    /// `prefix`; `None` when no field waits for it.
    pub(in super::super) fn of(model: &SemanticModel, prefix: &str, owner: &str) -> Option<Self> {
        let name = owner.strip_prefix(prefix).unwrap_or(owner);
        model.waiting_classes.contains(name).then(|| Self {
            class: owner.to_owned(),
            base: model
                .class_model
                .bases
                .get(name)
                .map(|base| qualified_class_name(prefix, base)),
            marked: model.destructor_classes.contains(name),
        })
    }
}

impl Builder<'_> {
    /// The base is complete and the class is not: the object runs as the base.
    pub(super) fn run_as_base(&mut self, object: ValueId, span: Span) {
        let base = self.building.as_ref().and_then(|state| state.base.clone());
        if let Some(base) = base {
            self.run_as(object, base, span);
        }
    }

    fn run_as(&mut self, object: ValueId, class: String, span: Span) {
        self.emit(Instruction::RunAs {
            object,
            class: class.into(),
            span,
        });
    }

    /// Every field the class declares has its value from here.
    pub(super) fn complete_fields(&mut self, span: Span) -> Result<(), Diagnostic> {
        let Some(Building {
            class,
            base,
            marked,
        }) = &self.building
        else {
            return Ok(());
        };
        let (class, extends, marked) = (class.clone(), base.is_some(), *marked);
        if self.terminated() || !(extends || marked) {
            return Ok(());
        }
        let object = self.receiver_value(span)?;
        if marked {
            self.mark_built(&class, object, span);
        }
        if extends {
            self.run_as(object, class, span);
        }
        Ok(())
    }

    fn receiver_value(&mut self, span: Span) -> Result<ValueId, Diagnostic> {
        let (receiver, ty) = self
            .receiver
            .clone()
            .ok_or_else(|| ir_error(bn_catalog::text("frontend", "msg.receiver_required"), span))?;
        Ok(self.load(receiver, ty, span))
    }

    /// Sets the mark of `class` on `object`.
    pub(crate) fn mark_built(&mut self, class: &str, object: ValueId, span: Span) {
        let value = self.value();
        self.emit(Instruction::Constant {
            destination: value,
            value: Constant::Boolean(true),
            ty: Type::Boolean,
            span,
        });
        self.emit(Instruction::SetMember {
            previous: None,
            object,
            value,
            ty: Type::Boolean,
            span,
            member: Box::new(mark(class)),
        });
    }

    /// Calls the `DESTRUCTOR` of `base` on the receiver of a `DESTRUCTOR`.
    pub(crate) fn emit_base_destructor(
        &mut self,
        base: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let receiver = self.receiver_value(span)?;
        let name = class_method_name(&self.prefix, base, "DESTRUCTOR");
        let callee = self.function_constant(&format!("@super:{name}"), span);
        let unused = self.value();
        self.emit(Instruction::Call {
            destination: unused,
            callee,
            arguments: vec![receiver],
            ty: Type::Named("VOID".into()),
            span,
        });
        Ok(())
    }

    /// Starts the body of the `DESTRUCTOR` of `class`, which an object without
    /// the mark skips: answers the block that follows the body.
    pub(crate) fn skip_unless_built(
        &mut self,
        class: &str,
        span: Span,
    ) -> Result<BlockId, Diagnostic> {
        let object = self.receiver_value(span)?;
        let condition = self.value();
        self.emit(Instruction::Member {
            destination: condition,
            object,
            ty: Type::Boolean,
            span,
            member: Box::new(mark(class)),
        });
        let (body, after) = (self.block(), self.block());
        self.terminate(Terminator::Branch {
            condition,
            then_block: body,
            else_block: after,
        });
        self.current = body;
        Ok(after)
    }
}

fn mark(class: &str) -> MemberRef {
    MemberRef {
        field: None,
        name: bn_ir::names::built_field(class),
        owner: class.to_owned(),
    }
}
