// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_diag::Diagnostic;
use bn_source::Span;
use bn_types::IntegerType;
use bn_value::Value;

/// # Errors
///
/// Returns `NUMERIC_OVERFLOW` when the count does not fit the integer type.
pub fn integer_from_i128_count(count: i128, span: Span) -> Result<Value, Diagnostic> {
    if !(0..=i128::from(i32::MAX)).contains(&count) {
        return Err(integer_overflow(span));
    }
    Ok(Value::Integer(count, IntegerType::Int32))
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn runtime_error(id: bn_diag::DiagId, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::single_text(id, message, span)
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn name_not_found(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::name_not_found(name, context, span)
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn index_out_of_bounds(
    index: impl std::fmt::Display,
    bound: impl std::fmt::Display,
    context: impl std::fmt::Display,
    span: Span,
) -> Diagnostic {
    Diagnostic::index_out_of_bounds(index, bound, context, span)
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn type_mismatch(
    expected: impl std::fmt::Display,
    actual: impl std::fmt::Display,
    context: impl std::fmt::Display,
    span: Span,
) -> Diagnostic {
    Diagnostic::type_mismatch(
        expected.to_string(),
        actual.to_string(),
        context.to_string(),
        span,
    )
}

pub(crate) fn integer_overflow(span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NUMERIC_OVERFLOW,
        vec![(
            "operation".into(),
            bn_diag::trap_texts::CONVERTING_TO_INTEGER.into(),
        )],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("numeric-overflow diagnostic schema")
}

#[must_use]
pub fn default_span() -> Span {
    Span {
        start: bn_source::Position {
            source_id: bn_source::Position::UNKNOWN_SOURCE,
            revision: bn_source::Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
        end: bn_source::Position {
            source_id: bn_source::Position::UNKNOWN_SOURCE,
            revision: bn_source::Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
    }
}
