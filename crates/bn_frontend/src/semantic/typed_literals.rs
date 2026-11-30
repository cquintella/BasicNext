//! Vector and `STRUCT` literals typed against an expected type.

#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
    /// The shape of a vector literal for a declared vector of `rank`
    /// dimensions: for `STRUCT` elements only the declared dimensions are
    /// measured, because the brackets below them are `STRUCT` literals.
    pub(crate) fn declared_vector_shape(
        &self,
        expression: &Expression,
        element: &Type,
        rank: usize,
    ) -> Option<Vec<usize>> {
        if self.struct_field_list(element).is_some() {
            vector_shape_to_depth(expression, rank)
        } else {
            vector_shape(expression)
        }
    }

    /// A vector literal with a declared destination (0.7.md, "Vector literals
    /// take a declared destination"): each element is checked against the
    /// declared element type by the assignment rules, and the literal (with
    /// each nested row) takes that element type. A literal whose shape is not
    /// rectangular or has another rank is typed from its elements, so the
    /// caller reports it as before.
    pub(crate) fn vector_literal_as(
        &mut self,
        expression: &Expression,
        element: &Type,
        shape: &[usize],
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let ty = Type::Vector {
            element: Box::new(element.clone()),
            dimensions: shape
                .iter()
                .map(|dimension| u64::try_from(*dimension).expect("usize fits u64"))
                .collect(),
        };
        if let ExpressionKind::Vector { values } = &expression.kind {
            for value in values {
                if shape.len() > 1 {
                    self.vector_literal_as(value, element, &shape[1..], locals)?;
                } else {
                    // An element is an assignment to the element type, so a
                    // `STRUCT` element may be a bracket literal (0.7.md,
                    // "STRUCT literals").
                    let actual = self.expression_as(value, element, locals)?;
                    if !self.compatible(element, &actual) {
                        return Err(value_mismatch(
                            element,
                            &actual,
                            VECTOR_LITERAL_ELEMENT,
                            value.span,
                        ));
                    }
                }
            }
        }
        self.record_expression(expression.id, expression.span, &ty, None);
        Ok(ty)
    }

    /// A bracket literal whose declared destination is a `STRUCT` (0.7.md,
    /// "STRUCT literals"): element `i` is an assignment to field `i`.
    pub(crate) fn struct_literal_as(
        &mut self,
        expression: &Expression,
        values: &[Expression],
        expected: &Type,
        fields: &[RecordMember],
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        if values.len() != fields.len() {
            return Err(type_mismatch(
                bn_catalog::fill(
                    "frontend",
                    "msg.struct_with_fields",
                    &[("count", &fields.len())],
                ),
                bn_catalog::fill(
                    "frontend",
                    "msg.literal_with_elements",
                    &[("count", &values.len())],
                ),
                bn_catalog::text("frontend", "msg.struct_literal"),
                expression.span,
            ));
        }
        for (value, field) in values.iter().zip(fields) {
            let actual = self.expression_as(value, &field.ty, locals)?;
            if !self.compatible(&field.ty, &actual) {
                return Err(value_mismatch(
                    &field.ty,
                    &actual,
                    bn_catalog::text("frontend", "msg.struct_literal_element"),
                    value.span,
                ));
            }
        }
        self.record_expression(expression.id, expression.span, expected, None);
        Ok(expected.clone())
    }
}
