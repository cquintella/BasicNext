//! Integer conversions and the overflow errors they report.

#![allow(clippy::wildcard_imports)]
use super::*;

/// # Errors
///
/// Returns `NUMERIC_OVERFLOW` when the count does not fit the integer type.
pub fn integer_from_count(count: usize, span: Span) -> Result<Value, Diagnostic> {
    let count = i128::try_from(count).map_err(|_| integer_overflow(span))?;
    integer_from_i128_count(count, span)
}

pub(super) fn integer_from_i128_count(count: i128, span: Span) -> Result<Value, Diagnostic> {
    if !(0..=i128::from(i32::MAX)).contains(&count) {
        return Err(integer_overflow(span));
    }
    Ok(Value::Integer(count, IntegerType::Int32))
}

pub(super) fn integer_from_u64(count: u64, span: Span) -> Result<Value, Diagnostic> {
    if count > 2_147_483_647 {
        return Err(integer_overflow(span));
    }
    Ok(Value::Integer(i128::from(count), IntegerType::Int32))
}

pub(super) fn integer_overflow(span: Span) -> Diagnostic {
    numeric_overflow(bn_diag::trap_texts::CONVERTING_TO_INTEGER, span)
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn numeric_overflow(operation: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NUMERIC_OVERFLOW,
        vec![("operation".into(), operation.into().into())],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("numeric-overflow diagnostic schema")
}

/// `NUMERIC_OVERFLOW` for an integer `value` that does not fit `kind`, worded
/// as a compiled program reports it (`converting V to T`).
#[must_use]
pub fn conversion_overflow(value: i128, kind: IntegerType, span: Span) -> Diagnostic {
    numeric_overflow(
        format!(
            "converting {value} to {}",
            bn_types::integer_type_name(kind)
        ),
        span,
    )
}

/// The length of a vector of `count` elements: it is its `LEN`, so it must
/// fit `INTEGER` (`0.7.md`, "Vectors"), else `NUMERIC_OVERFLOW`.
pub(super) fn vector_length(count: u64, span: Span) -> Result<usize, Diagnostic> {
    integer_from_u64(count, span)?;
    usize::try_from(count).map_err(|_| integer_overflow(span))
}

/// What `Length` counts in `elements`: its rows, or the elements of every row.
/// The rows of a vector have one length, so the first one stands for them.
pub(super) fn counted(elements: &[Value], unit: bn_ir::LengthUnit) -> usize {
    let mut count = elements.len();
    let mut row = elements;
    while unit == bn_ir::LengthUnit::Elements
        && let Some(Value::Vector(inner)) = row.first()
    {
        // Creating the vector checked that the product is an `INTEGER`.
        count = count.saturating_mul(inner.len());
        row = inner;
    }
    count
}
