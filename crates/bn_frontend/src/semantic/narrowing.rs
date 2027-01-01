//! Type narrowing by `IS` tests and where it ends.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;
use crate::tested_names::{tested_name, usable};

impl Analyzer {
    pub(crate) fn narrowed_locals(
        &self,
        condition: &Expression,
        locals: &HashMap<String, Symbol>,
        truth: bool,
    ) -> Result<HashMap<String, Symbol>, Diagnostic> {
        if let ExpressionKind::Unary { operator, operand } = &condition.kind
            && operator == "NOT"
        {
            return self.narrowed_locals(operand, locals, !truth);
        }
        let ExpressionKind::Binary {
            operator,
            left,
            right,
        } = &condition.kind
        else {
            return Ok(locals.clone());
        };
        if operator == "AND" {
            if !truth {
                return Ok(locals.clone());
            }
            let left_locals = self.narrowed_locals(left, locals, true)?;
            return self.narrowed_locals(right, &left_locals, true);
        }
        if operator == "OR" {
            if truth {
                return Ok(locals.clone());
            }
            let left_locals = self.narrowed_locals(left, locals, false)?;
            return self.narrowed_locals(right, &left_locals, false);
        }
        if !matches!(operator.as_str(), "IS" | "Assign" | "NotEqual") {
            return Ok(locals.clone());
        }
        let mut narrowed = locals.clone();
        if truth
            && operator == "IS"
            && let Some(tested) = tested_name(right)
            && let Some(symbol) = self.tested_names.get(&tested.span)
        {
            narrowed.insert(tested.name.clone(), symbol.clone());
        }
        let ExpressionKind::Name { name } = &left.kind else {
            return Ok(narrowed);
        };
        let test_type = if operator == "IS" {
            self.resolve_type(is_test_type(right).ok_or_else(|| {
                error(
                    DiagId::INVALID_ALTERNATIVE_USE,
                    "IS requires a valid type test",
                    right.span,
                )
            })?)
        } else {
            let Some(test_type) = is_test_type(right) else {
                return Ok(locals.clone());
            };
            if !matches!(test_type, Type::Null | Type::NotAvailable | Type::EndOfFile) {
                return Ok(locals.clone());
            }
            test_type
        };
        let symbol = narrowed
            .get_mut(name)
            .ok_or_else(|| name_not_found(name, "this scope", left.span))?;
        let Type::Alternative(alternatives) = &symbol.ty else {
            return Ok(narrowed);
        };
        let truth = if operator == "NotEqual" {
            !truth
        } else {
            truth
        };
        symbol.ty = narrowed_type(alternatives, &test_type, truth);
        Ok(narrowed)
    }

    /// The names of `condition` can be used where its value is `truth`.
    pub(crate) fn mark_usable(&mut self, condition: &Expression, truth: bool) {
        self.usable_names
            .extend(usable(condition, truth).iter().map(|name| name.span));
    }

    /// `IS T AS name` (0.7.md, "Naming the tested value"): declares `name`,
    /// an immutable local that holds the tested value and has the type the
    /// test narrows it to.
    pub(crate) fn declare_tested_name(
        &mut self,
        subject: &Type,
        test: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<(), Diagnostic> {
        let Some(tested) = tested_name(test) else {
            return Ok(());
        };
        let Type::Alternative(alternatives) = subject else {
            return Err(error(
                DiagId::INVALID_ALTERNATIVE_USE,
                bn_catalog::fill(
                    "frontend",
                    "msg.tested_name_needs_alternative",
                    &[("name", &tested.name), ("type", &display(subject))],
                ),
                tested.span,
            ));
        };
        if !self.usable_names.contains(&tested.span) {
            return Err(error(
                DiagId::INVALID_ALTERNATIVE_USE,
                bn_catalog::fill(
                    "frontend",
                    "msg.tested_name_unusable",
                    &[("name", &tested.name)],
                ),
                tested.span,
            ));
        }
        if locals.contains_key(&tested.name) {
            return Err(duplicate_name(&tested.name, tested.span));
        }
        // An expression may be analyzed again with another expected type.
        if self.tested_names.contains_key(&tested.span) {
            return Ok(());
        }
        let test_type = is_test_type(test).map_or(Type::Unknown, |ty| self.resolve_type(ty));
        let mut symbol = self.symbol(narrowed_type(alternatives, &test_type, true), true);
        symbol.declared_ty = subject.clone();
        self.record_symbol(&tested.name, &symbol, tested.span);
        self.tested_names.insert(tested.span, symbol);
        Ok(())
    }

    pub(crate) fn is_tested_name(&self, symbol: &Symbol) -> bool {
        self.tested_names.values().any(|name| name.id == symbol.id)
    }

    /// An assignment ends the narrowing of its target: only an `IS` test
    /// narrows, as Swift's optionals (0.7.md, "`IS` narrowing"; BDFL
    /// decision, 2026-10-26).
    pub(crate) fn end_narrowing_of_target(
        target: &Expression,
        locals: &mut HashMap<String, Symbol>,
    ) {
        if let ExpressionKind::Name { name } = &target.kind {
            Self::end_narrowing_of(name, locals);
        }
    }

    /// Ends the narrowing of every binding in `written` (the writes of a
    /// nested block) that `locals` knows.
    pub(crate) fn end_narrowings(written: &HashSet<String>, locals: &mut HashMap<String, Symbol>) {
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each name ends its own narrowing: the order changes nothing"
        )]
        for name in written {
            Self::end_narrowing_of(name, locals);
        }
    }

    fn end_narrowing_of(name: &str, locals: &mut HashMap<String, Symbol>) {
        if let Some(symbol) = locals.get_mut(name) {
            symbol.ty = symbol.declared_ty.clone();
        }
    }
}

/// The members of an alternative left where a test for `test_type` is `truth`.
/// Whether a value of type `subject` may be what `IS` `test` asks for.
pub(crate) fn may_hold(subject: &Type, test: &Type) -> bool {
    match (subject, test) {
        (Type::Alternative(members), Type::Vector { .. } | Type::Pointer { .. }) => {
            members.iter().any(|member| answers(member, test))
        }
        (Type::Alternative(_), _) => compatible(subject, test),
        _ => answers(subject, test),
    }
}

/// Whether `test` names `member`. A vector test names the declared dimensions,
/// or any first one with `T[]` (0.7.md, "Testing a vector").
fn answers(member: &Type, test: &Type) -> bool {
    match (member, test) {
        (
            Type::Vector {
                element: held,
                dimensions: declared,
            },
            Type::Vector {
                element: tested,
                dimensions,
            },
        ) => bn_types::dimensions_accept(dimensions, declared) && compatible(held, tested),
        (Type::Vector { .. }, _) | (_, Type::Vector { .. }) => false,
        _ => compatible(member, test),
    }
}

fn narrowed_type(alternatives: &[Type], test_type: &Type, truth: bool) -> Type {
    let choices: Vec<Type> = alternatives
        .iter()
        .filter(|alternative| answers(alternative, test_type) == truth)
        .cloned()
        .collect();
    match choices.as_slice() {
        [] => Type::Unknown,
        [ty] => ty.clone(),
        _ => Type::Alternative(choices),
    }
}
