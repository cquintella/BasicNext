//! Recording the analysed type of each expression in the semantic model.

#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
    pub(crate) fn record_expression(
        &mut self,
        id: ExprId,
        span: Span,
        ty: &Type,
        symbol_id: Option<SymbolId>,
    ) {
        let resolved = ResolvedExpression {
            id,
            span,
            type_name: display(ty),
            ty: ty.clone(),
            symbol_id,
            member_target: None,
        };
        if let Some(existing) = self.resolved_mut(id) {
            *existing = resolved;
        } else {
            self.expression_index.insert(id, self.expressions.len());
            self.expressions.push(resolved);
        }
    }

    /// Records the resolved return type at its reference, where lowering reads
    /// it: `Pets.Animal` names an imported class, not a local one.
    pub(crate) fn record_return_type(
        &mut self,
        signature: Option<&FunctionSignature>,
        ty: Option<&Type>,
    ) {
        if let (Some(signature), Some(ty)) = (signature, ty)
            && !signature.return_type.alternatives.is_empty()
        {
            self.return_types
                .insert(signature.return_type.span, ty.clone());
        }
    }

    /// An integer constant operand (`2`, `-2`, `2 * 3`) takes the
    /// floating-point type of the other operand when its value fits exactly
    /// (0.7.md, "Numeric operands"; BDFL decision, 2026-10-28), so both
    /// backends see `FLOAT op FLOAT`; lowering emits the constant as that
    /// floating-point value. A constant that does not fit keeps its integer
    /// type.
    pub(crate) fn literal_takes_float_type(
        &mut self,
        operand: &Expression,
        operand_type: &Type,
        other_type: &Type,
    ) {
        let kind = match other_type {
            Type::Float(kind) => *kind,
            Type::FloatLiteral => FloatType::Float64,
            _ => return,
        };
        let Type::IntegerLiteral(value) = operand_type else {
            return;
        };
        if crate::types::literals::integer_literal_as_float(value, kind).is_some() {
            self.record_expression(operand.id, operand.span, &Type::Float(kind), None);
        }
    }
}
