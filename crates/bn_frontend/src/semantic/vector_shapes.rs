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

/// Whether `NEW` of `ty` makes a region, not an object (0.7.ebnf,
/// `region-element-type`).
pub(crate) fn makes_region(ty: &Type) -> bool {
    matches!(ty, Type::Integer(_) | Type::Float(_) | Type::String)
}

#[must_use]
pub(crate) fn static_len(ty: &Type) -> Option<u64> {
    if is_numeric(ty) {
        return Some(1);
    }
    if let Type::Vector { dimensions, .. } = ty {
        return bn_types::dimension_product(dimensions);
    }
    None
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
        } => (
            element,
            bn_types::dimensions_accept(expected_dimensions, dimensions),
        ),
        Type::Pointer { element, .. } => (
            element,
            bn_types::dimensions_accept(expected_dimensions, &[bn_types::Dimension::Open]),
        ),
        _ => return false,
    };
    open && is_float(expected) && is_numeric(actual)
}
