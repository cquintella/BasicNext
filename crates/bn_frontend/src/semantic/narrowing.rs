//! Type narrowing by `IS` tests and where it ends.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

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
        let ExpressionKind::Name { name } = &left.kind else {
            return Ok(locals.clone());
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
        let mut narrowed = locals.clone();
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
        let choices: Vec<Type> = if truth {
            alternatives
                .iter()
                .filter(|alternative| compatible(alternative, &test_type))
                .cloned()
                .collect()
        } else {
            alternatives
                .iter()
                .filter(|alternative| !compatible(alternative, &test_type))
                .cloned()
                .collect()
        };
        symbol.ty = match choices.as_slice() {
            [] => Type::Unknown,
            [ty] => ty.clone(),
            _ => Type::Alternative(choices),
        };
        Ok(narrowed)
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
