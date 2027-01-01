// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Locals declared with vectors of computed dimensions, alone or as members of
//! an alternative (0.7.md, "Vectors"): each value such a local receives is
//! compared with the declared dimensions and copied.

#[allow(clippy::wildcard_imports)]
use super::*;
use bn_types::Dimension;
use bn_types::alternatives::member_code;

/// A vector type of a declaration, and the values of its computed dimensions.
#[derive(Clone, Debug)]
pub(crate) struct DeclaredVector {
    ty: Type,
    computed: Vec<ValueId>,
}

/// The vectors that `ty` declares with one of the `computed` dimensions, which
/// come in the order of the declaration.
pub(super) fn declared_vectors(ty: &Type, computed: &[ValueId]) -> Vec<DeclaredVector> {
    let mut computed = computed.iter().copied();
    members(ty)
        .iter()
        .filter(|member| is_computed_vector(member))
        .map(|member| DeclaredVector {
            ty: member.clone(),
            computed: dimensions(member)
                .iter()
                .filter(|dimension| dimension.is_runtime())
                .filter_map(|_| computed.next())
                .collect(),
        })
        .collect()
}

/// Whether a value of type `ty` may be a vector of computed dimensions.
pub(super) fn holds_computed_vector(ty: &Type) -> bool {
    members(ty).iter().any(is_computed_vector)
}

fn members(ty: &Type) -> &[Type] {
    match ty {
        Type::Alternative(members) => members,
        single => std::slice::from_ref(single),
    }
}

fn dimensions(ty: &Type) -> &[Dimension] {
    match ty {
        Type::Vector { dimensions, .. } => dimensions,
        _ => &[],
    }
}

impl Builder<'_> {
    /// The copy of `value` that a local of type `ty` keeps, after the check of
    /// the dimensions `declared` for it; `local` names it in its declaration.
    pub(super) fn checked_copy(
        &mut self,
        value: ValueId,
        ty: &Type,
        declared: &[DeclaredVector],
        local: Option<SymbolId>,
        span: Span,
    ) -> ValueId {
        for vector in declared {
            self.check_dimensions(value, ty, vector, local, span);
        }
        let source = self.owned_value(value, span);
        let destination = self.value();
        self.emit(Instruction::Copy {
            destination,
            source,
            ty: ty.clone(),
            span,
        });
        destination
    }

    pub(super) fn check_dimensions(
        &mut self,
        value: ValueId,
        ty: &Type,
        declared: &DeclaredVector,
        local: Option<SymbolId>,
        span: Span,
    ) {
        let mut computed = declared.computed.iter().copied();
        let lengths: Vec<ValueId> = dimensions(&declared.ty)
            .iter()
            .map(|dimension| {
                let Some(length) = dimension.fixed() else {
                    return computed
                        .next()
                        .expect("a value for each computed dimension");
                };
                self.constant(
                    Constant::Integer(length.to_string()),
                    Type::Integer(crate::types::IntegerType::Int32),
                    span,
                )
            })
            .collect();
        let is_alternative = matches!(ty, Type::Alternative(_));
        let member = member_code(&declared.ty).filter(|_| is_alternative);
        // The declaration checks its dimensions whatever the value is.
        let compared = match self.value_types.get(&value) {
            Some(held @ Type::Vector { .. })
                if is_alternative
                    && (member_code(held) != member
                        || dimensions(held).len() != lengths.len()
                        || members(ty).contains(held) && !is_computed_vector(held)) =>
            {
                self.constant(Constant::Null, Type::Null, span)
            }
            _ => value,
        };
        self.emit(Instruction::CheckDimensions {
            vector: compared,
            member,
            dimensions: lengths.into(),
            declares: local,
            span,
        });
    }

    pub(crate) fn constant(&mut self, value: Constant, ty: Type, span: Span) -> ValueId {
        let destination = self.value();
        self.emit(Instruction::Constant {
            destination,
            value,
            ty,
            span,
        });
        destination
    }

    /// Whether the vector literal `expression` has a row that is the storage of
    /// a place, and no vector made for the literal.
    pub(super) fn holds_borrowed_row(&self, expression: &Expression) -> bool {
        let ExpressionKind::Vector { values } = &expression.kind else {
            return false;
        };
        crate::stack::guarded(|| {
            values.iter().any(|value| {
                self.holds_borrowed_row(value)
                    || matches!(
                        value.kind,
                        ExpressionKind::Name { .. }
                            | ExpressionKind::Member { .. }
                            | ExpressionKind::Index { .. }
                    ) && matches!(expression_type(self.model, value), Ok(Type::Vector { .. }))
            })
        })
    }
}
