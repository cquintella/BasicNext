// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The names `IS T AS name` gives (0.7.md, "Naming the tested value"): which
//! ones a condition leaves to the code that runs when it holds, and to the
//! code that runs when it does not.

use crate::ast::{Expression, ExpressionKind, IfBranch, TestedName};
use crate::semantic::guarantees_return;

/// The names of `condition` that can be used where its value is `truth`, in
/// source order. Each name is in one of the two answers at most.
pub(crate) fn usable(condition: &Expression, truth: bool) -> Vec<&TestedName> {
    let mut names = Vec::new();
    collect(condition, truth, &mut names);
    names
}

fn collect<'a>(condition: &'a Expression, truth: bool, names: &mut Vec<&'a TestedName>) {
    crate::stack::guarded(|| match &condition.kind {
        ExpressionKind::Unary { operator, operand } if operator == "NOT" => {
            collect(operand, !truth, names);
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => match operator.as_str() {
            "AND" | "OR" if truth == (operator == "AND") => {
                collect(left, truth, names);
                collect(right, truth, names);
            }
            "IS" if truth => names.extend(tested_name(right)),
            _ => {}
        },
        _ => {}
    });
}

/// The name the right operand of `IS` gives.
pub(crate) fn tested_name(test: &Expression) -> Option<&TestedName> {
    match &test.kind {
        ExpressionKind::TypeTest { name, .. } => name.as_ref(),
        _ => None,
    }
}

/// Whether the statements after an `IF` are reached only when no branch was
/// taken: it has no `ELSE`, and every branch returns or stops.
pub(crate) fn only_untaken_path_continues(branches: &[IfBranch], has_else: bool) -> bool {
    !has_else
        && branches
            .iter()
            .all(|branch| guarantees_return(&branch.body.statements))
}
