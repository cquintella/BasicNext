//! The dimensions of vectors whose lengths the program computes (0.7.md,
//! "Vectors"): their size limits, and the check of a declaration or assignment.

#![allow(clippy::wildcard_imports)]
use super::*;

/// A declared dimension as a length.
pub(super) fn dimension(held: Option<&Value>, span: Span) -> Result<usize, Diagnostic> {
    let Some(held) = held else {
        return Err(runtime_error(
            bn_diag::DiagId::UNINITIALIZED_VALUE,
            bn_catalog::text("frontend", "msg.vector_dimension_unavailable"),
            span,
        ));
    };
    let written = integer(held, span)?.0;
    let length = u64::try_from(written).map_err(|_| {
        runtime_error(
            if written < 0 {
                bn_diag::DiagId::INVALID_VECTOR_DIMENSION
            } else {
                bn_diag::DiagId::NUMERIC_OVERFLOW
            },
            bn_diag::trap_texts::VECTOR_DIMENSION_NEGATIVE,
            span,
        )
    })?;
    super::overflow::vector_length(length, span)
}

/// The number of elements is the `LEN` of the vector, so it must fit `INTEGER`;
/// so must the rows of each level, which a later dimension of `0` leaves without
/// elements but not without their own space.
pub(super) fn check_size(dimensions: &[usize], span: Span) -> Result<(), Diagnostic> {
    let largest = i32::MAX as usize;
    let product = |dimensions: &[usize]| {
        dimensions
            .iter()
            .fold(1_usize, |count, length| count.saturating_mul(*length))
    };
    let elements = if dimensions.contains(&0) {
        0
    } else {
        product(dimensions)
    };
    super::overflow::vector_length(elements as u64, span)?;
    if (1..dimensions.len()).any(|level| product(&dimensions[..level]) > largest) {
        return Err(runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_catalog::text("memory", "allocation.not_reserved"),
            span,
        ));
    }
    Ok(())
}

/// Stops unless `vector` has the `declared` dimensions.
pub(super) fn check_declared(
    vector: &Value,
    declared: &[usize],
    span: Span,
) -> Result<(), Diagnostic> {
    let mut held = vector;
    for length in declared {
        let Value::Vector(rows) = held else {
            break;
        };
        if rows.len() != *length {
            return Err(Diagnostic::vector_assignment_length(span));
        }
        // The rows have one length, and a vector without rows shows none.
        let Some(row) = rows.first() else {
            break;
        };
        held = row;
    }
    Ok(())
}

/// Stops unless `stored`, which goes over `replaced` in a place of type `ty`,
/// has its dimensions. The type gives those of any other vector.
pub(super) fn check_replaced(
    ty: &Type,
    replaced: &Value,
    stored: &Value,
    span: Span,
) -> Result<(), Diagnostic> {
    let Type::Vector { dimensions, .. } = ty else {
        return Ok(());
    };
    // `Null`: the binding was released, and holds no vector to compare.
    if !dimensions.contains(&bn_types::RUNTIME_DIMENSION) || !matches!(replaced, Value::Vector(_)) {
        return Ok(());
    }
    let mut lengths = Vec::with_capacity(dimensions.len());
    let mut held = replaced;
    while lengths.len() < dimensions.len()
        && let Value::Vector(rows) = held
    {
        lengths.push(rows.len());
        let Some(row) = rows.first() else {
            break;
        };
        held = row;
    }
    check_declared(stored, &lengths, span)
}
