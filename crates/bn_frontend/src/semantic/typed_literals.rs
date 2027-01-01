//! Vector and `STRUCT` literals typed against an expected type.

#![allow(clippy::wildcard_imports)]
use super::*;
use bn_types::Dimension;

/// Whether `expression` has brackets for `rank` dimensions, and below them only
/// those of `records`.
fn brackets_fit(expression: &Expression, rank: usize, records: bool) -> bool {
    match &expression.kind {
        ExpressionKind::Vector { values } => {
            if rank == 0 {
                return records;
            }
            values
                .iter()
                .all(|value| brackets_fit(value, rank - 1, records))
        }
        ExpressionKind::Literal(_) => rank == 0,
        _ => true,
    }
}

/// The type of a literal of `count` elements, or of `count` `rows`.
fn literal_type(element: Type, count: usize, rows: Option<Vec<Dimension>>) -> Type {
    let length = u64::try_from(count).expect("usize fits u64");
    let mut dimensions = vec![Dimension::Fixed(length)];
    dimensions.extend(rows.unwrap_or_default());
    Type::Vector {
        element: Box::new(element),
        dimensions,
    }
}

fn not_rectangular(span: Span) -> Diagnostic {
    type_mismatch(
        bn_catalog::text("frontend", "msg.rectangular_vector"),
        bn_catalog::text("frontend", "msg.inconsistent_dimensions"),
        bn_catalog::text("frontend", "msg.vector_literal"),
        span,
    )
}

/// The dimensions of the rows `rows` and of one more, `row`. One that either
/// computes is known only when the program runs, which compares the rows.
fn joined_rows(
    rows: Option<Vec<Dimension>>,
    row: &Type,
    span: Span,
) -> Result<Vec<Dimension>, Diagnostic> {
    let Type::Vector { dimensions, .. } = row else {
        return Err(not_rectangular(span));
    };
    let Some(rows) = rows else {
        return Ok(dimensions.clone());
    };
    if rows.len() != dimensions.len() {
        return Err(not_rectangular(span));
    }
    rows.iter()
        .zip(dimensions)
        .map(|(one, other)| {
            if one == other {
                Ok(*one)
            } else if one.is_runtime() || other.is_runtime() {
                Ok(Dimension::Computed)
            } else {
                Err(not_rectangular(span))
            }
        })
        .collect()
}

impl Analyzer {
    /// Whether the brackets of `expression` may be those of a vector of `rank`
    /// dimensions with this `element`: a row is a literal, or an expression
    /// that is no literal. The brackets below the elements belong to `STRUCT`
    /// literals. Any other literal is typed from its elements, and its
    /// destination reports it.
    pub(crate) fn has_rank(&self, expression: &Expression, element: &Type, rank: usize) -> bool {
        brackets_fit(expression, rank, self.struct_field_list(element).is_some())
    }

    /// A vector literal with a declared destination (0.7.md, "Vector literals
    /// take a declared destination") of these `dimensions`: each element is
    /// checked against the declared element type by the assignment rules, and
    /// the literal takes that element type. An element that is a vector is a
    /// row, checked against that of the destination.
    pub(crate) fn vector_literal_as(
        &mut self,
        expression: &Expression,
        values: &[Expression],
        element: &Type,
        dimensions: &[Dimension],
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let rest = dimensions.get(1..).unwrap_or_default();
        let destination = if rest.is_empty() {
            element.clone()
        } else {
            Type::Vector {
                element: Box::new(element.clone()),
                dimensions: rest.to_vec(),
            }
        };
        let mut rows: Option<Vec<Dimension>> = None;
        for value in values {
            // An element is an assignment to the element type, so a `STRUCT`
            // element may be a bracket literal (0.7.md, "STRUCT literals").
            let actual = self.expression_as(value, &destination, locals)?;
            let literal_row =
                !rest.is_empty() && matches!(value.kind, ExpressionKind::Vector { .. });
            if !literal_row && !self.storable(&destination, &actual) {
                return Err(value_mismatch(
                    &destination,
                    &actual,
                    VECTOR_LITERAL_ELEMENT,
                    value.span,
                ));
            }
            if !rest.is_empty() {
                rows = Some(joined_rows(rows, &actual, expression.span)?);
            }
        }
        let ty = literal_type(element.clone(), values.len(), rows);
        self.record_expression(expression.id, expression.span, &ty, None);
        Ok(ty)
    }

    /// A vector literal with no declared destination: its type is that of its
    /// first element, and the assignment rules check the others against it.
    pub(crate) fn undeclared_vector_literal(
        &mut self,
        expression: &Expression,
        values: &[Expression],
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let mut first: Option<Type> = None;
        let mut rows: Option<Vec<Dimension>> = None;
        for value in values {
            let actual = self.expression(value, locals)?;
            let row = matches!(actual, Type::Vector { .. });
            if first.is_some() && row != rows.is_some() {
                return Err(not_rectangular(expression.span));
            }
            if row {
                rows = Some(joined_rows(rows, &actual, expression.span)?);
            }
            let Some(expected) = &first else {
                first = Some(match actual {
                    Type::Vector { element, .. } => *element,
                    scalar => scalar,
                });
                continue;
            };
            let expected = default_literal_type(expected.clone());
            let held = match &actual {
                Type::Vector { element, .. } => element,
                scalar => scalar,
            };
            if !self.storable(&expected, held) {
                let whole = |element: Type| match &actual {
                    Type::Vector { dimensions, .. } => Type::Vector {
                        element: Box::new(element),
                        dimensions: dimensions.clone(),
                    },
                    _ => element,
                };
                return Err(value_mismatch(
                    &whole(expected),
                    &actual,
                    VECTOR_LITERAL_ELEMENT,
                    value.span,
                ));
            }
        }
        let Some(element) = first else {
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.inferable_element_type"),
                bn_catalog::text("frontend", "msg.empty_vector"),
                bn_catalog::text("frontend", "msg.vector_literal"),
                expression.span,
            ));
        };
        if matches!(element, Type::IntegerLiteral(_)) {
            for value in values {
                self.settle_integer_constant(value, VECTOR_LITERAL_ELEMENT)?;
            }
        }
        Ok(literal_type(
            default_literal_type(element),
            values.len(),
            rows,
        ))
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
