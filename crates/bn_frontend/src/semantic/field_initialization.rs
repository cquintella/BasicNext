// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The first value of a field in the `CONSTRUCTOR` (0.7.md, "First value in
//! the constructor"): which fields are missing at each point of its body.

use std::collections::{BTreeSet, HashSet};

use super::{Analyzer, DeclarationKind, Type, error, requires_initializer};
use crate::ast::compound_binary_operator;
use crate::ast::{
    Block, Expression, ExpressionKind, ForHeader, IfBranch, Item, Program, Statement,
};
use crate::diagnostic::{DiagId, Diagnostic};
use bn_source::Span;

/// The missing fields, or `None` where no path arrives.
type Missing = Option<BTreeSet<String>>;

/// The body of the `CONSTRUCTOR` among the members of a class.
pub(crate) fn constructor_body(members: &[Statement]) -> Option<&Block> {
    members.iter().find_map(|member| match member {
        Statement::MemberFunction {
            name,
            body: Some(body),
            ..
        } if name == "CONSTRUCTOR" => Some(body),
        _ => None,
    })
}

/// The classes of `program` with a `DESTRUCTOR` written in Basic Next.
pub(crate) fn classes_with_destructor(program: &Program) -> HashSet<String> {
    program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                statements,
                ..
            } if statements.iter().any(|member| {
                matches!(member, Statement::MemberFunction { name, body: Some(_), .. }
                    if name == "DESTRUCTOR")
            }) =>
            {
                Some(name.clone())
            }
            _ => None,
        })
        .collect()
}

/// What a constructor may not do while a field is missing.
#[derive(Clone, Copy)]
enum Misuse {
    End,
    Read,
    OfSelf,
}

/// The state of a loop a statement can leave or repeat.
struct Loop {
    kind: &'static str,
    exits: Missing,
    repeats: Missing,
}

/// The walk over one constructor.
struct Walk<'a> {
    /// The methods of the class and of its bases.
    methods: HashSet<&'a str>,
    loops: Vec<Loop>,
    completing: HashSet<crate::ast::ExprId>,
}

impl Analyzer {
    /// Refuses the paths of the constructor `body` of `class` that use the
    /// object before its fields have their values, or leave one without.
    pub(crate) fn check_field_initialization(
        &mut self,
        class: &str,
        members: &[Statement],
        body: &Block,
    ) -> Result<(), Diagnostic> {
        let mut missing = BTreeSet::new();
        for member in members {
            let Statement::Binding {
                name,
                type_ref,
                initialized: false,
                supplied: false,
                is_static: false,
                span,
                ..
            } = member
            else {
                continue;
            };
            let ty = self.resolve_reference(type_ref);
            if requires_initializer(type_ref) || self.type_requires_initializer(&ty) {
                missing.insert(name.clone());
                self.constructor_fields.insert(*span);
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let mut walk = Walk {
            methods: self
                .members
                .get(class)
                .into_iter()
                .flatten()
                .filter(|(_, member)| !member.mutable && matches!(member.ty, Type::Function { .. }))
                .map(|(name, _)| name.as_str())
                .collect(),
            loops: Vec::new(),
            completing: HashSet::new(),
        };
        let end = walk.block(&body.statements, Some(missing))?;
        ends(&end, body.span)?;
        let completing = walk.completing;
        self.completing_targets.extend(completing);
        self.waiting_classes.insert(class.to_owned());
        Ok(())
    }
}

/// `RETURN`, or the end of the body, with a field missing.
fn ends(missing: &Missing, span: Span) -> Result<(), Diagnostic> {
    refuse(missing.as_ref(), Misuse::End, span)
}

fn refuse(
    missing: Option<&BTreeSet<String>>,
    misuse: Misuse,
    span: Span,
) -> Result<(), Diagnostic> {
    let Some(name) = missing.and_then(BTreeSet::first) else {
        return Ok(());
    };
    let name: &[(&str, &dyn std::fmt::Display)] = &[("name", name)];
    let detail = match misuse {
        Misuse::End => bn_catalog::fill("frontend", "msg.field_missing_at_end", name),
        Misuse::Read => bn_catalog::fill("frontend", "msg.field_missing_read", name),
        Misuse::OfSelf => bn_catalog::fill("frontend", "msg.field_missing_self", name),
    };
    Err(error(DiagId::FIELD_NOT_INITIALIZED, detail, span))
}

/// Where two paths meet, a field is missing if one of them misses it.
fn join(left: Missing, right: Missing) -> Missing {
    match (left, right) {
        (Some(mut left), Some(right)) => {
            left.extend(right);
            Some(left)
        }
        (one, other) => one.or(other),
    }
}

/// The field `SELF.field` names.
fn field_of_self(target: &Expression) -> Option<&str> {
    match &target.kind {
        ExpressionKind::Member { object, name } if is_self(object) => Some(name),
        _ => None,
    }
}

fn is_self(expression: &Expression) -> bool {
    matches!(&expression.kind, ExpressionKind::Name { name } if name == "SELF")
}

impl Walk<'_> {
    fn block(&mut self, statements: &[Statement], at: Missing) -> Result<Missing, Diagnostic> {
        crate::stack::guarded(|| {
            statements
                .iter()
                .try_fold(at, |at, statement| self.statement(statement, at))
        })
    }

    fn statement(&mut self, statement: &Statement, at: Missing) -> Result<Missing, Diagnostic> {
        // Code no path reaches has a diagnostic of its own.
        let Some(missing) = at else {
            return Ok(None);
        };
        match statement {
            Statement::Assignment {
                target,
                operator,
                value,
                ..
            } => {
                if compound_binary_operator(operator).is_none()
                    && let Some(name) = field_of_self(target)
                {
                    self.uses(value, &missing)?;
                    let mut left = missing;
                    if left.remove(name) && left.is_empty() {
                        self.completing.insert(target.id);
                    }
                    return Ok(Some(left));
                }
                self.uses(target, &missing)?;
                self.uses(value, &missing)?;
            }
            Statement::Return { value, span } => {
                self.all(value, &missing)?;
                ends(&Some(missing), *span)?;
                return Ok(None);
            }
            Statement::Stop { code, .. } => {
                self.uses(code, &missing)?;
                return Ok(None);
            }
            Statement::Control { kind, target, .. } => {
                if let Some(left) = self.loops.iter_mut().rev().find(|left| left.kind == target) {
                    let state = if kind == "EXIT" {
                        &mut left.exits
                    } else {
                        &mut left.repeats
                    };
                    *state = join(state.take(), Some(missing));
                }
                return Ok(None);
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => return self.branches(branches, otherwise.as_ref(), missing),
            // The body may run no time: what it assigns does not count after.
            Statement::While {
                condition, body, ..
            } => {
                self.uses(condition, &missing)?;
                self.loop_body("WHILE", body, &missing)?;
            }
            Statement::For { header, body, .. } => {
                match header {
                    ForHeader::Counted {
                        start, end, step, ..
                    } => self.all([start, end].into_iter().chain(step), &missing)?,
                    ForHeader::Each { iterable, .. } => self.uses(iterable, &missing)?,
                }
                self.loop_body("FOR", body, &missing)?;
            }
            Statement::Repeat {
                condition, body, ..
            } => {
                let (end, left) = self.loop_body("REPEAT", body, &missing)?;
                let tested = join(end, left.repeats);
                if let Some(missing) = &tested {
                    self.uses(condition, missing)?;
                }
                return Ok(join(tested, left.exits));
            }
            Statement::Binding {
                initializer,
                additional_initializers,
                ..
            } => self.all(initializer.iter().chain(additional_initializers), &missing)?,
            Statement::Destructuring { source: value, .. }
            | Statement::ClearScreen { console: value, .. }
            | Statement::Beep { console: value, .. }
            | Statement::Release { value, .. }
            | Statement::Call {
                expression: value, ..
            } => self.uses(value, &missing)?,
            Statement::Print { values, .. } => self.all(values, &missing)?,
            Statement::Input { prompt, target, .. } => {
                self.all(prompt.as_deref(), &missing)?;
                self.uses(target, &missing)?;
            }
            Statement::MemberFunction { .. } => {}
        }
        Ok(Some(missing))
    }

    /// An `IF` from `missing`: what each way through it leaves missing.
    fn branches(
        &mut self,
        branches: &[IfBranch],
        otherwise: Option<&Block>,
        missing: BTreeSet<String>,
    ) -> Result<Missing, Diagnostic> {
        let mut after = None;
        for branch in branches {
            self.uses(&branch.condition, &missing)?;
            let end = self.block(&branch.body.statements, Some(missing.clone()))?;
            after = join(after, end);
        }
        let untaken = match otherwise {
            Some(block) => self.block(&block.statements, Some(missing))?,
            None => Some(missing),
        };
        Ok(join(after, untaken))
    }

    /// The body of a loop from `missing`: how its end is reached, and the ways
    /// `EXIT` and `CONTINUE` leave it.
    fn loop_body(
        &mut self,
        kind: &'static str,
        body: &Block,
        missing: &BTreeSet<String>,
    ) -> Result<(Missing, Loop), Diagnostic> {
        self.loops.push(Loop {
            kind,
            exits: None,
            repeats: None,
        });
        let end = self.block(&body.statements, Some(missing.clone()));
        let left = self.loops.pop().expect("the loop this function entered");
        Ok((end?, left))
    }

    fn all<'e>(
        &self,
        expressions: impl IntoIterator<Item = &'e Expression>,
        missing: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        expressions
            .into_iter()
            .try_for_each(|expression| self.uses(expression, missing))
    }

    /// Refuses what `expression` may not do while fields are missing.
    fn uses(&self, expression: &Expression, missing: &BTreeSet<String>) -> Result<(), Diagnostic> {
        if missing.is_empty() {
            return Ok(());
        }
        crate::stack::guarded(|| self.uses_unguarded(expression, missing))
    }

    fn uses_unguarded(
        &self,
        expression: &Expression,
        missing: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        let span = expression.span;
        if let Some(name) = field_of_self(expression) {
            if missing.contains(name) {
                let read = BTreeSet::from([name.to_owned()]);
                return refuse(Some(&read), Misuse::Read, span);
            }
            if self.methods.contains(name) {
                return refuse(Some(missing), Misuse::OfSelf, span);
            }
            return Ok(());
        }
        if is_self(expression) {
            return refuse(Some(missing), Misuse::OfSelf, span);
        }
        match &expression.kind {
            ExpressionKind::Name { .. }
            | ExpressionKind::Literal(_)
            | ExpressionKind::Super
            | ExpressionKind::HostCapability { .. }
            | ExpressionKind::TypeTest { .. } => Ok(()),
            ExpressionKind::Input { prompt } => self.all(prompt.as_deref(), missing),
            ExpressionKind::Length { operand: inner }
            | ExpressionKind::SizeOf { operand: inner }
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Member { object: inner, .. }
            | ExpressionKind::Cast { value: inner, .. }
            | ExpressionKind::Increment { target: inner, .. } => self.uses(inner, missing),
            ExpressionKind::Vector { values }
            | ExpressionKind::New {
                arguments: values, ..
            } => self.all(values, missing),
            ExpressionKind::Binary { left, right, .. }
            | ExpressionKind::Index {
                object: left,
                index: right,
            }
            | ExpressionKind::Await {
                handle: left,
                timeout: right,
            } => {
                self.uses(left, missing)?;
                self.uses(right, missing)
            }
            ExpressionKind::Call {
                callee: called,
                arguments,
            }
            | ExpressionKind::AsyncCoreSubmit {
                target: called,
                arguments,
            } => {
                self.uses(called, missing)?;
                self.all(arguments, missing)
            }
        }
    }
}
