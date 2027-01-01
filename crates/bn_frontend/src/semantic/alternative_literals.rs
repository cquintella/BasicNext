//! Bracket literals whose declared destination is an alternative (0.7.md,
//! "Bracket literals in alternative types").

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

/// What one literal gave for one destination (`None`: with no destination).
type Trial = (Option<Type>, Result<Type, Diagnostic>);

/// The trials of the literals inside the one being typed. Each pair of a
/// literal and a destination is analysed once, so the cost of nested
/// alternatives is not the product of their members.
pub(crate) type LiteralTrials = HashMap<ExprId, Vec<Trial>>;

/// What a bracket literal is in an alternative.
enum Choice {
    /// It takes this member.
    Member(Type),
    /// No member is written with brackets.
    NoBrackets,
    /// None accepts it, or more than one does: the destination refuses it.
    Unsettled,
}

/// The error of a literal that settles on none of `members`: one in its elements
/// (`own`) is told as it is, but a mismatch among them says nothing of the
/// members, which are what was wanted.
fn unsettled(own: Diagnostic, members: &[Type], count: usize, span: Span) -> Diagnostic {
    if own.code != DiagId::TYPE_MISMATCH.code() {
        return own;
    }
    type_mismatch(
        display(&Type::Alternative(members.to_vec())),
        bn_catalog::fill(
            "frontend",
            "msg.literal_with_elements",
            &[("count", &count)],
        ),
        bn_catalog::text("frontend", "msg.vector_literal"),
        span,
    )
}

impl Analyzer {
    /// The type of the bracket literal `expression` where one of `members` is
    /// wanted: the literal is typed as the member it takes.
    pub(crate) fn literal_in_alternative(
        &mut self,
        expression: &Expression,
        values: &[Expression],
        members: &[Type],
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let outermost = self.literal_trials.is_none();
        self.literal_trials.get_or_insert_default();
        let result = match self.chosen_member(expression, members, locals) {
            Choice::Member(member) => self.expression_as(expression, &member, locals),
            Choice::NoBrackets => self.expression(expression, locals),
            Choice::Unsettled => self
                .expression(expression, locals)
                .map_err(|own| unsettled(own, members, values.len(), expression.span)),
        };
        if outermost {
            self.literal_trials = None;
        }
        result
    }

    /// The member of `members` that the literal takes: the one it is with no
    /// destination, or else the only one that accepts it.
    fn chosen_member(
        &mut self,
        expression: &Expression,
        members: &[Type],
        locals: &HashMap<String, Symbol>,
    ) -> Choice {
        let candidates: Vec<&Type> = members
            .iter()
            .filter(|member| {
                matches!(member, Type::Vector { .. }) || self.struct_field_list(member).is_some()
            })
            .collect();
        // The only candidate is checked as a declared type, which names the
        // element that does not fit.
        match candidates.as_slice() {
            [] => return Choice::NoBrackets,
            [only] => return Choice::Member((*only).clone()),
            _ => {}
        }
        // An own type it does not have (`[1, "a"]`) leaves the members to ask.
        if let Ok(own) = self.literal_trial(expression, None, locals) {
            let same = candidates.iter().find(|member| ***member == own);
            let held =
                same.or_else(|| candidates.iter().find(|member| self.storable(member, &own)));
            if let Some(member) = held {
                return Choice::Member((**member).clone());
            }
        }
        let mut accepted = None;
        for member in candidates {
            let fits = self
                .literal_trial(expression, Some(member), locals)
                .is_ok_and(|actual| self.storable(member, &actual));
            if fits && accepted.replace(member).is_some() {
                return Choice::Unsettled;
            }
        }
        accepted.map_or(Choice::Unsettled, |member| Choice::Member(member.clone()))
    }

    /// Types `expression` against `destination` to learn whether it fits. The
    /// analysis that follows replaces what this one recorded.
    fn literal_trial(
        &mut self,
        expression: &Expression,
        destination: Option<&Type>,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let known = self
            .literal_trials
            .as_ref()
            .and_then(|trials| trials.get(&expression.id))
            .and_then(|trials| trials.iter().find(|(ty, _)| ty.as_ref() == destination));
        if let Some((_, result)) = known {
            return result.clone();
        }
        let (symbols, next_symbol) = (self.symbols.len(), self.next_symbol);
        let result = match destination {
            Some(member) => self.expression_as(expression, member, locals),
            None => self.expression(expression, locals),
        };
        self.symbols.truncate(symbols);
        self.next_symbol = next_symbol;
        self.literal_trials
            .get_or_insert_default()
            .entry(expression.id)
            .or_default()
            .push((destination.cloned(), result.clone()));
        result
    }
}
