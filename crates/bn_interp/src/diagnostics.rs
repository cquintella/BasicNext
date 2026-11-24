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
    let message = message.into();
    // Only identities with one free-text fact (`message`, `detail`,
    // `operation`, …); typed identities have their own constructors
    // (`name_not_found`, `index_out_of_bounds`, `type_mismatch`).
    let arguments = match id.argument_schema() {
        [only] => vec![(only.name.into(), message.into())],
        schema => unreachable!(
            "{} needs its typed constructor ({} arguments)",
            id.code(),
            schema.len()
        ),
    };
    Diagnostic::structured(
        id,
        arguments,
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("runtime compatibility diagnostic schema")
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn name_not_found(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), name.into().into()),
            ("context".into(), context.into().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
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
    Diagnostic::structured(
        bn_diag::DiagId::INDEX_OUT_OF_BOUNDS,
        vec![
            ("index".into(), index.to_string().into()),
            ("bound".into(), bound.to_string().into()),
            ("context".into(), context.to_string().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("index-out-of-bounds diagnostic schema")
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
    Diagnostic::structured(
        bn_diag::DiagId::TYPE_MISMATCH,
        vec![
            ("expected".into(), expected.to_string().into()),
            ("actual".into(), actual.to_string().into()),
            ("context".into(), context.to_string().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("type-mismatch diagnostic schema")
}

pub(crate) fn integer_overflow(span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NUMERIC_OVERFLOW,
        vec![("operation".into(), "converting a value to INTEGER".into())],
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
