//! Vector shapes and lengths.

#![allow(clippy::wildcard_imports)]
use super::*;

/// The context a vector literal element names in a `TYPE_MISMATCH`.
pub(crate) const VECTOR_LITERAL_ELEMENT: &str = "vector literal element";

pub(crate) fn allocation_length(arguments: &[Expression]) -> PointerLength {
    arguments.first().map_or(PointerLength::One, |length| {
        let ExpressionKind::Literal(Literal::Integer(length)) = &length.kind else {
            return PointerLength::Dynamic;
        };
        parse_integer(length)
            .and_then(|length| u64::try_from(length).ok())
            .map_or(PointerLength::Dynamic, PointerLength::Fixed)
    })
}

#[must_use]
pub(crate) fn static_len(ty: &Type) -> Option<u64> {
    if is_numeric(ty) {
        return Some(1);
    }
    if let Type::Vector { dimensions, .. } = ty {
        return crate::types::dimension_product(dimensions);
    }
    None
}

#[must_use]
pub(crate) fn dimension_product(dimensions: &[u64]) -> Option<u64> {
    crate::types::dimension_product(dimensions)
}

/// Whether a vector of the dimensions `actual` may go where `expected` is
/// declared. A dimension that `expected` leaves to run time takes any: the open
/// first one of a parameter (0.7.md, vectors, A8), and those a local computes,
/// which its declaration and each assignment check.
pub(crate) fn open_dimensions(expected: &[u64], actual: &[u64]) -> bool {
    expected.len() == actual.len()
        && expected.iter().zip(actual).all(|(expected, actual)| {
            *expected == bn_types::RUNTIME_DIMENSION || expected == actual
        })
}

pub(crate) fn pointer_lengths_compatible(expected: PointerLength, actual: PointerLength) -> bool {
    match (expected, actual) {
        (PointerLength::One, PointerLength::One)
        | (PointerLength::Dynamic, PointerLength::Fixed(_) | PointerLength::Dynamic)
        | (PointerLength::Fixed(_), PointerLength::Dynamic) => true,
        (PointerLength::Fixed(expected), PointerLength::Fixed(actual)) => expected == actual,
        _ => false,
    }
}

pub(crate) fn pointer_literal_length_mismatch(expected: &Type, actual: &Type) -> bool {
    matches!(
        (expected, actual),
        (
            Type::Pointer {
                length: PointerLength::Fixed(expected),
                ..
            },
            Type::Pointer {
                length: PointerLength::Fixed(actual),
                ..
            }
        ) if expected != actual
    )
}

pub(crate) fn vector_shape(expression: &Expression) -> Option<Vec<usize>> {
    vector_shape_to_depth(expression, usize::MAX)
}

/// The shape of a bracket literal down to `depth` levels of brackets; the
/// brackets below that depth belong to the elements (a `STRUCT` literal
/// inside a vector of `STRUCT`s) and are not measured. `None` when a measured
/// level is not rectangular.
pub(crate) fn vector_shape_to_depth(expression: &Expression, depth: usize) -> Option<Vec<usize>> {
    let ExpressionKind::Vector { values } = &expression.kind else {
        return Some(Vec::new());
    };
    if depth == 0 {
        return Some(Vec::new());
    }
    let mut element_shape = None;
    for value in values {
        let shape = vector_shape_to_depth(value, depth - 1)?;
        if let Some(expected) = &element_shape {
            if expected != &shape {
                return None;
            }
        } else {
            element_shape = Some(shape);
        }
    }
    let mut shape = vec![values.len()];
    if let Some(element_shape) = element_shape {
        shape.extend(element_shape);
    }
    Some(shape)
}

/// Whether `actual` is a numeric vector or region that a native member reads
/// as `FLOAT`: it receives the element type with the vector and converts each
/// element itself (the "Vector parameters" rule of the library contracts). A
/// function with a body reads its elements in place, so it takes only
/// vectors of its own element type (0.7.md, open parameter).
pub(crate) fn read_as_float(expected: &Type, actual: &Type) -> bool {
    let Type::Vector {
        element: expected,
        dimensions: expected_dimensions,
    } = expected
    else {
        return false;
    };
    let (actual, open) = match actual {
        Type::Vector {
            element,
            dimensions,
        } => (element, open_dimensions(expected_dimensions, dimensions)),
        Type::Pointer { element, .. } => (
            element,
            open_dimensions(expected_dimensions, &[bn_types::RUNTIME_DIMENSION]),
        ),
        _ => return false,
    };
    open && is_float(expected) && is_numeric(actual)
}
