// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Operands that stay in use while code of the program runs.
//!
//! A read of a field, a `STATIC` or an element borrows what the place holds.
//! A call may give the place another content while the caller, or the function
//! that received the value, still uses the old one (0.7.md, lifetime points:
//! the caller keeps the argument alive for the whole call). Such a value is
//! retained; a `STRUCT`, a vector, or an alternative that may hold one of them,
//! which is stored inside its place, is copied. Either way it becomes a
//! temporary of its statement. The end of the locals at a `RETURN` is such code
//! too: it releases objects and runs their `DESTRUCTOR`s. No other
//! function assigns to a local: only an increment in the same statement can
//! change a value read from one.

use super::declared_vectors::holds_computed_vector;
use super::ownership::may_hold_object;
use super::places::Place;
use super::{
    AssignPlace, Builder, Diagnostic, Expression, ExpressionKind, ExpressionLowering, ForHeader,
    Instruction, Span, Statement, Type, ValueId, expression_type, is_namespace_type,
};
use crate::ast::Block;
use bn_types::literals::{NumericClass, numeric_alternative};

impl Builder<'_> {
    /// Lowers `operands` in order. `used_by_call` says that what receives them
    /// may run code of the program.
    pub(super) fn operands(
        &mut self,
        operands: &[Expression],
        used_by_call: bool,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        // Found once: a long literal is not searched again for each element.
        let last_call = operands
            .iter()
            .rposition(|operand| self.may_run_code(operand))
            .unwrap_or(0);
        let increments_end = operands
            .iter()
            .rposition(|operand| increments(operand, &|_| true))
            .map_or(0, |last| last + 1);
        let mut values = Vec::with_capacity(operands.len());
        for (index, operand) in operands.iter().enumerate() {
            let later = operands.get(index + 1..increments_end).unwrap_or_default();
            values.push(self.read_operand(operand, later, used_by_call || index < last_call)?);
        }
        Ok(values)
    }

    /// Lowers `operand`. When the `later` operands, or the call that receives it,
    /// may change the place it was read from, its value stays as it was read
    /// until the end of the statement.
    pub(super) fn operand(
        &mut self,
        operand: &Expression,
        later: &[Expression],
        used_by_call: bool,
    ) -> Result<ValueId, Diagnostic> {
        let outlives_code =
            used_by_call || later.iter().any(|expression| self.may_run_code(expression));
        self.read_operand(operand, later, outlives_code)
    }

    /// A numeric literal compared with an alternative type, as the member it
    /// would be stored as (0.7.md, "Numeric literals in alternative types"); any
    /// other operand as it is.
    pub(super) fn literal_as_member(
        &mut self,
        value: ValueId,
        ty: &Type,
        other: &Type,
        span: Span,
    ) -> ValueId {
        let (Some(class), Type::Alternative(members)) = (NumericClass::of_literal(ty), other)
        else {
            return value;
        };
        let Some(member) = numeric_alternative(members, class) else {
            return value;
        };
        let destination = self.value();
        self.emit(Instruction::Cast {
            destination,
            value,
            ty: member.clone(),
            span,
        });
        destination
    }

    fn read_operand(
        &mut self,
        operand: &Expression,
        later: &[Expression],
        outlives_code: bool,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.expression(operand)?;
        if !reads_place(operand) {
            return Ok(value);
        }
        let changes = match self.local_storage(operand) {
            Some(name) => {
                self.stores_inline(operand)
                    && later
                        .iter()
                        .any(|expression| increments(expression, &|root| root == name))
            }
            None => outlives_code,
        };
        Ok(if changes {
            self.keep(value, operand.span)
        } else {
            value
        })
    }

    /// The value of a `RETURN`, which the objects that end with the function,
    /// its locals and the temporaries of the statement, neither change nor free.
    pub(super) fn returned(&mut self, expression: &Expression) -> Result<ValueId, Diagnostic> {
        let value = self.expression(expression)?;
        let in_object = reads_place(expression) && self.local_storage(expression).is_none();
        Ok(if in_object && self.ends_objects(value) {
            self.keep(value, expression.span)
        } else {
            value
        })
    }

    /// Whether a `RETURN` of `value` ends an object of this function.
    fn ends_objects(&self, value: ValueId) -> bool {
        let mut temporaries = self.owned.iter().chain(&self.held);
        temporaries.any(|(owned, _)| {
            *owned != value && self.value_types.get(owned).is_some_and(may_hold_object)
        }) || self
            .scopes
            .iter()
            .flatten()
            .any(|(_, ty, _)| may_hold_object(ty))
    }

    /// `value` as it is now, until the end of the statement.
    pub(super) fn keep(&mut self, value: ValueId, span: Span) -> ValueId {
        if self.owned.iter().any(|(owned, _)| *owned == value) {
            return value;
        }
        let Some(ty) = self.value_types.get(&value).cloned() else {
            return value;
        };
        if self.is_inline(&ty) {
            return self.copy_inline(value, ty, span);
        }
        if !self.is_arc(&ty) {
            return value;
        }
        let kept = self.owned_value(value, span);
        self.owned.push((kept, span));
        kept
    }

    /// A copy of the vector `value`, of its own until the end of the statement.
    pub(super) fn copied_vector(&mut self, value: ValueId, span: Span) -> ValueId {
        match self.value_types.get(&value).cloned() {
            Some(ty) => self.copy_inline(value, ty, span),
            None => value,
        }
    }

    /// A copy of a value stored inside its place, in a local of its own.
    fn copy_inline(&mut self, value: ValueId, ty: Type, span: Span) -> ValueId {
        let counted = self.is_arc(&ty);
        let stored = self.owned_value(value, span);
        // No binding is declared with the computed length of a vector.
        if holds_computed_vector(&ty) {
            let copy = self.value();
            self.emit(Instruction::Copy {
                destination: copy,
                source: stored,
                ty,
                span,
            });
            if counted {
                self.owned.push((copy, span));
            }
            return copy;
        }
        let local = self.hidden_local();
        self.emit(Instruction::Store {
            previous: None,
            symbol: local,
            value: stored,
            ty: ty.clone(),
            span,
        });
        if !counted {
            return self.load(local, ty, span);
        }
        let copy = self.value();
        self.emit(Instruction::Take {
            destination: copy,
            symbol: local,
            ty,
            span,
        });
        self.owned.push((copy, span));
        copy
    }

    /// Keeps the objects `place` stores into, when the value it receives may
    /// run code of the program.
    pub(super) fn keep_place(&mut self, place: &mut Place<'_>, value: &Expression) {
        if self.may_run_code(value) {
            self.keep_objects(place);
        }
    }

    /// Keeps the objects a resolved place stores into.
    pub(super) fn keep_objects(&mut self, place: &mut Place<'_>) {
        match place {
            Place::Direct { place, target } => {
                if let AssignPlace::Member { object, .. }
                | AssignPlace::MemberIndex { object, .. } = place
                {
                    *object = self.keep(*object, target.span);
                }
            }
            Place::Through(through) => self.keep_objects(through.parent_mut()),
        }
    }

    /// The collection of a `FOR EACH`, which visits what it held at the start
    /// whatever `body` does (0.7.md, "Control flow").
    pub(super) fn iterated(
        &mut self,
        iterable: &Expression,
        body: &Block,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.expression(iterable)?;
        let changes = match self.local_storage(iterable) {
            Some(name) => assigns_to(&body.statements, &|root| root == name),
            None => {
                assigns_to(&body.statements, &|_| true)
                    || body
                        .statements
                        .iter()
                        .any(|statement| self.statement_runs_code(statement))
            }
        };
        Ok(if changes {
            self.keep(value, iterable.span)
        } else {
            value
        })
    }

    /// The local whose own storage holds the value of `expression`; `None`
    /// when the way to it goes through an object, a region or a `STATIC`.
    fn local_storage<'e>(&self, expression: &'e Expression) -> Option<&'e str> {
        let mut current = expression;
        loop {
            match &current.kind {
                ExpressionKind::Name { name } => return Some(name),
                ExpressionKind::Member { object, .. } | ExpressionKind::Index { object, .. }
                    if self.stores_inline(object) =>
                {
                    current = object;
                }
                _ => return None,
            }
        }
    }

    /// Whether the way to `object`, a path of fields below a name, goes through
    /// another object, which running code can replace.
    pub(super) fn passes_object(&self, object: &Expression) -> bool {
        let mut current = object;
        while let ExpressionKind::Member { object, .. } = &current.kind {
            // `Module.Class` is a name, not a place.
            if expression_type(self.model, current).is_ok_and(|ty| is_namespace_type(&ty)) {
                return false;
            }
            if !self.stores_inline(current) {
                return true;
            }
            current = object;
        }
        false
    }

    /// Whether `place` holds its value inside itself. A name of the host, such
    /// as `HOST.Args`, has no type of its own: it is no storage of the program.
    fn stores_inline(&self, place: &Expression) -> bool {
        expression_type(self.model, place).is_ok_and(|ty| self.is_inline(&ty))
    }

    /// Whether a value of `ty` is, or may be, stored inside its place, with no
    /// count.
    fn is_inline(&self, ty: &Type) -> bool {
        match ty {
            Type::Vector { .. } => true,
            Type::Alternative(members) => members.iter().any(|member| self.is_inline(member)),
            _ => self
                .struct_default_name(ty)
                .is_some_and(|name| self.methods.contains(&name)),
        }
    }

    /// Whether evaluating `expression` may run code of the program: a call,
    /// `NEW`, or the use of a class, whose `STATIC` initializers may still
    /// have to run.
    pub(super) fn may_run_code(&self, expression: &Expression) -> bool {
        crate::stack::guarded(|| self.expression_runs_code(expression))
    }

    fn expression_runs_code(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Literal(_)
            | ExpressionKind::Name { .. }
            | ExpressionKind::Super
            | ExpressionKind::HostCapability { .. }
            | ExpressionKind::TypeTest { .. } => false,
            ExpressionKind::Input { prompt } => prompt
                .as_ref()
                .is_some_and(|prompt| self.may_run_code(prompt)),
            ExpressionKind::Length { operand }
            | ExpressionKind::SizeOf { operand }
            | ExpressionKind::Unary { operand, .. } => self.may_run_code(operand),
            ExpressionKind::Cast { value, .. } => self.may_run_code(value),
            ExpressionKind::Increment { target, .. } => self.may_run_code(target),
            ExpressionKind::Vector { values } => {
                values.iter().any(|value| self.may_run_code(value))
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.may_run_code(left) || self.may_run_code(right)
            }
            ExpressionKind::Index { object, index } => {
                self.may_run_code(object) || self.may_run_code(index)
            }
            ExpressionKind::Member { object, .. } => {
                expression_type(self.model, object).map_or(true, |ty| is_class_name(&ty))
                    || self.may_run_code(object)
            }
            ExpressionKind::Call { callee, arguments } => {
                !self.is_plain_call(callee, arguments)
                    || arguments.iter().any(|argument| self.may_run_code(argument))
            }
            ExpressionKind::New { .. }
            | ExpressionKind::AsyncCoreSubmit { .. }
            | ExpressionKind::Await { .. } => true,
        }
    }

    /// A call of a function of the language or of the standard library, which
    /// receives nothing that leads back to the program.
    pub(super) fn is_plain_call(&self, callee: &Expression, arguments: &[Expression]) -> bool {
        let known = match &callee.kind {
            ExpressionKind::Name { name } => {
                !self.methods.contains(&format!("{}{name}", self.prefix))
                    && self
                        .model
                        .expression(callee.id)
                        .is_none_or(|resolved| resolved.symbol_id.is_none())
            }
            ExpressionKind::Member { object, .. } => matches!(
                expression_type(self.model, object),
                Ok(Type::Module(module)) if self.model.standard_modules.contains(&module)
            ),
            _ => false,
        };
        known
            && arguments
                .iter()
                .all(|argument| expression_type(self.model, argument).is_ok_and(|ty| is_plain(&ty)))
    }

    fn statement_runs_code(&self, statement: &Statement) -> bool {
        // The end of a scope may run a `DESTRUCTOR`, as a store may.
        self.methods.has_destructors()
            || nested_blocks(statement)
                .iter()
                .any(|block| block.iter().any(|inner| self.statement_runs_code(inner)))
            || own_expressions(statement)
                .iter()
                .any(|expression| self.may_run_code(expression))
    }
}

/// Whether the value of `expression` is what a place holds; any other one is new.
fn reads_place(expression: &Expression) -> bool {
    let mut current = expression;
    while let ExpressionKind::Cast { value, .. } = &current.kind {
        current = value;
    }
    matches!(
        current.kind,
        ExpressionKind::Name { .. } | ExpressionKind::Member { .. } | ExpressionKind::Index { .. }
    )
}

/// The name of a class, whose first use runs its `STATIC` initializers.
const fn is_class_name(ty: &Type) -> bool {
    matches!(ty, Type::TypeName(_) | Type::ImportedTypeName { .. })
}

/// A value that leads to no function or object of the program.
fn is_plain(ty: &Type) -> bool {
    match ty {
        Type::Integer(_) | Type::Float(_) | Type::Boolean | Type::String => true,
        Type::Vector { element, .. } => is_plain(element),
        _ => false,
    }
}

/// The blocks inside `statement`.
fn nested_blocks(statement: &Statement) -> Vec<&[Statement]> {
    match statement {
        Statement::If {
            branches,
            otherwise,
            ..
        } => branches
            .iter()
            .map(|branch| &branch.body)
            .chain(otherwise)
            .map(|block| block.statements.as_slice())
            .collect(),
        Statement::While { body, .. }
        | Statement::Repeat { body, .. }
        | Statement::For { body, .. } => vec![&body.statements],
        _ => Vec::new(),
    }
}

/// The expressions `statement` evaluates itself, outside its blocks.
fn own_expressions(statement: &Statement) -> Vec<&Expression> {
    match statement {
        Statement::If { branches, .. } => branches.iter().map(|branch| &branch.condition).collect(),
        Statement::While { condition, .. } | Statement::Repeat { condition, .. } => {
            vec![condition]
        }
        Statement::For { header, .. } => match header {
            ForHeader::Counted {
                start, end, step, ..
            } => [start, end].into_iter().chain(step).collect(),
            ForHeader::Each { iterable, .. } => vec![iterable],
        },
        Statement::Binding {
            initializer,
            additional_initializers,
            ..
        } => initializer.iter().chain(additional_initializers).collect(),
        Statement::Destructuring { source, .. } => vec![source],
        Statement::Assignment { target, value, .. } => vec![target, value],
        Statement::Return { value, .. } => value.iter().collect(),
        Statement::Print { values, .. } => values.iter().collect(),
        Statement::Input { prompt, target, .. } => {
            prompt.as_deref().into_iter().chain([target]).collect()
        }
        Statement::Call { expression, .. } => vec![expression],
        Statement::ClearScreen { .. }
        | Statement::Beep { .. }
        | Statement::Release { .. }
        | Statement::Stop { .. }
        | Statement::Control { .. }
        | Statement::MemberFunction { .. } => Vec::new(),
    }
}

/// Whether `statements` store into a place whose first name satisfies `root`.
fn assigns_to(statements: &[Statement], root: &dyn Fn(&str) -> bool) -> bool {
    statements.iter().any(|statement| {
        let stores = match statement {
            Statement::Assignment { target, .. } | Statement::Input { target, .. } => {
                root_name(target).is_none_or(root)
            }
            _ => false,
        };
        stores
            || own_expressions(statement)
                .iter()
                .any(|expression| increments(expression, root))
            || nested_blocks(statement)
                .iter()
                .any(|block| assigns_to(block, root))
    })
}

/// Whether `expression` increments a place whose first name satisfies `root`.
fn increments(expression: &Expression, root: &dyn Fn(&str) -> bool) -> bool {
    crate::stack::guarded(|| match &expression.kind {
        ExpressionKind::Increment { target, .. } => root_name(target).is_none_or(root),
        ExpressionKind::Length { operand }
        | ExpressionKind::SizeOf { operand }
        | ExpressionKind::Unary { operand, .. } => increments(operand, root),
        ExpressionKind::Cast { value, .. } => increments(value, root),
        ExpressionKind::Vector { values } => values.iter().any(|value| increments(value, root)),
        ExpressionKind::Binary { left, right, .. } => {
            increments(left, root) || increments(right, root)
        }
        ExpressionKind::Index { object, index } => {
            increments(object, root) || increments(index, root)
        }
        ExpressionKind::Member { object, .. } => increments(object, root),
        ExpressionKind::Call { callee, arguments } => {
            increments(callee, root) || arguments.iter().any(|value| increments(value, root))
        }
        ExpressionKind::New { arguments, .. }
        | ExpressionKind::AsyncCoreSubmit { arguments, .. } => {
            arguments.iter().any(|value| increments(value, root))
        }
        ExpressionKind::Await { handle, timeout } => {
            increments(handle, root) || increments(timeout, root)
        }
        ExpressionKind::Input { prompt } => prompt
            .as_ref()
            .is_some_and(|prompt| increments(prompt, root)),
        ExpressionKind::Literal(_)
        | ExpressionKind::Name { .. }
        | ExpressionKind::Super
        | ExpressionKind::HostCapability { .. }
        | ExpressionKind::TypeTest { .. } => false,
    })
}

/// The name a place starts with.
fn root_name(target: &Expression) -> Option<&str> {
    let mut current = target;
    loop {
        match &current.kind {
            ExpressionKind::Name { name } => return Some(name),
            ExpressionKind::Member { object, .. } | ExpressionKind::Index { object, .. } => {
                current = object;
            }
            _ => return None,
        }
    }
}
