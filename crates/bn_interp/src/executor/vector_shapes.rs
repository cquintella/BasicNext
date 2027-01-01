//! The dimensions of vectors whose lengths the program computes (0.7.md,
//! "Vectors"): their size limits, and the check of a declaration or assignment.

#![allow(clippy::wildcard_imports)]
use super::*;
use bn_types::Dimension;
use bn_types::alternatives::{
    element_part, has_same_element_vectors, member_code, member_taking, options,
};
use std::sync::Arc;

/// States the member of the alternative `to` that holds `held`, a value of the
/// type `from`. Where the elements tell the member, what an earlier
/// alternative stated ends.
pub(super) fn hold_member(held: &mut Value, from: &Type, to: &Type) {
    if !has_same_element_vectors(options(to)) {
        if let Value::Vector(items) = held
            && items.held_as().is_some()
        {
            Arc::make_mut(items).hold_as(None);
        }
        return;
    }
    let told_apart =
        matches!(from, Type::Alternative(members) if has_same_element_vectors(members));
    let source = match from {
        Type::Alternative(members) => members
            .iter()
            .find(|member| holds_member(held, member, told_apart)),
        single => Some(single),
    };
    let Some(Type::Vector { dimensions, .. }) =
        source.and_then(|source| member_taking(source, options(to)))
    else {
        return;
    };
    if let Value::Vector(items) = held
        && items.held_as() != Some(dimensions)
    {
        Arc::make_mut(items).hold_as(Some(dimensions));
    }
}

/// Whether a check of dimensions compares `held`, of an alternative type, whose
/// members `compared` have them.
pub(super) fn compares(held: &Value, compared: &[Type]) -> bool {
    compared
        .iter()
        .any(|member| holds_member(held, member, true))
}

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

/// The lengths of `vector` for up to `rank` dimensions; one without rows shows
/// none below them.
fn lengths(vector: &Value, rank: usize) -> Vec<usize> {
    let mut lengths = Vec::with_capacity(rank);
    let mut held = vector;
    while lengths.len() < rank
        && let Value::Vector(rows) = held
    {
        lengths.push(rows.len());
        let Some(row) = rows.first() else {
            break;
        };
        held = row;
    }
    lengths
}

/// Stops unless the `rows` of a literal of type `ty` have the same dimensions.
/// Its type gives those that no row computes.
pub(super) fn check_rows(ty: &Type, rows: &[Value], span: Span) -> Result<(), Diagnostic> {
    let Type::Vector { dimensions, .. } = ty else {
        return Ok(());
    };
    let below = dimensions.get(1..).unwrap_or_default();
    let Some((first, others)) = rows.split_first() else {
        return Ok(());
    };
    if !bn_types::has_runtime_dimension(below) {
        return Ok(());
    }
    let declared = lengths(first, below.len());
    others
        .iter()
        .try_for_each(|row| check_declared(row, &declared, span))
}

/// Whether `held`, a value of an alternative type, is its vector `member`. The IR
/// states the member where the elements do not tell it.
pub(super) fn holds_member(held: &Value, member: &Type, told_apart: bool) -> bool {
    let (Value::Vector(items), Type::Vector { dimensions, .. }) = (held, member) else {
        return false;
    };
    let is_other = |stated: &[Dimension]| {
        stated.len() != dimensions.len()
            || (stated.iter().zip(dimensions)).any(|(held, own)| held.fixed() != own.fixed())
    };
    if told_apart && items.held_as().is_some_and(is_other) {
        return false;
    }
    let rank = dimensions.len();
    let member = member_code(member).map(element_part);
    let mut leaf = held;
    let mut depth = 0;
    while let Value::Vector(rows) = leaf {
        depth += 1;
        let Some(row) = rows.first() else {
            return depth <= rank
                && rows
                    .member()
                    .map(element_part)
                    .is_none_or(|held| Some(held) == member);
        };
        leaf = row;
    }
    depth == rank
        && element_type(leaf).is_none_or(|element| crate::compare::vector_code(element) == member)
}

/// A type with the `member_code` of `value`; `None` where a value does not
/// tell it.
fn element_type(value: &Value) -> Option<Type> {
    Some(match value {
        Value::Integer(_, kind) => Type::Integer(*kind),
        Value::Float(_, kind) => Type::Float(*kind),
        Value::Boolean(_) => Type::Boolean,
        Value::String(_) => Type::String,
        Value::Date(_) => Type::Named("DATE".into()),
        Value::Time(_) => Type::Named("TIME".into()),
        Value::TimeZone(_) => Type::Named("TIMEZONE".into()),
        Value::Error { .. } => Type::Named("Error".into()),
        Value::Object { class, .. } => Type::Named(class.to_string()),
        Value::Record { record } => Type::Named(record.type_name().to_string()),
        _ => return None,
    })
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
    if !bn_types::has_runtime_dimension(dimensions) || !matches!(replaced, Value::Vector(_)) {
        return Ok(());
    }
    let lengths = lengths(replaced, dimensions.len());
    check_declared(stored, &lengths, span)
}
