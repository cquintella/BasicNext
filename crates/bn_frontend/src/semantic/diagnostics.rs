//! Diagnostics of the semantic analysis, built with their facts.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

pub(crate) fn length_type(ty: &Type, span: Span) -> Result<Type, Diagnostic> {
    if is_numeric(ty) {
        return Ok(Type::Integer(IntegerType::Int32));
    }
    match ty {
        Type::HostArgs
        | Type::String
        | Type::Pointer {
            length: PointerLength::Dynamic,
            ..
        } => Ok(Type::Integer(IntegerType::Int32)),
        Type::Pointer { element, .. } if is_void(element) => Ok(Type::Integer(IntegerType::Int32)),
        Type::Vector { dimensions, .. } => {
            if !dimensions.contains(&u64::MAX) {
                require_integer_fit(dimension_product(dimensions), span)?;
            }
            Ok(Type::Integer(IntegerType::Int32))
        }
        Type::Pointer {
            length: PointerLength::Fixed(length),
            ..
        } => {
            require_integer_fit(Some(*length), span)?;
            Ok(Type::Integer(IntegerType::Int32))
        }
        _ => Err(super::type_mismatch(
            "numeric, STRING, vector or pointer",
            display(ty),
            "LEN",
            span,
        )),
    }
}

pub(crate) fn require_integer_fit(value: Option<u64>, span: Span) -> Result<(), Diagnostic> {
    match value {
        Some(value) if value <= 2_147_483_647 => Ok(()),
        None | Some(_) => Err(error(
            DiagId::NUMERIC_OVERFLOW,
            "result does not fit INTEGER",
            span,
        )),
    }
}

/// `NAME_NOT_FOUND` with its facts: the name, and where it was looked up.
pub(crate) fn name_not_found(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), DiagnosticValue::Text(name.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
}

/// A diagnostic whose identity takes one free-text fact (`LEGACY_MESSAGE`
/// or `DETAIL`); identities with typed facts have their own constructor.
pub(crate) fn error(id: DiagId, message: impl Into<String>, span: Span) -> Diagnostic {
    let argument_name = match id.argument_schema() {
        [only] => only.name,
        schema => unreachable!(
            "{} needs an explicit argument mapping ({} arguments)",
            id.code(),
            schema.len()
        ),
    };
    Diagnostic::structured(
        id,
        vec![(argument_name.into(), DiagnosticValue::Text(message.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("single-argument schema for registered diagnostics")
}

/// `TYPE_MISMATCH` for a value of type `actual` where `expected` is required.
/// An integer literal out of the range of an integer type names its value
/// and the range; "INT32, but found INT32" said neither.
pub(crate) fn value_mismatch(
    expected: &Type,
    actual: &Type,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    if let (Type::Integer(kind), Type::IntegerLiteral(value)) = (expected, actual) {
        return integer_out_of_range(*kind, value, context, span);
    }
    type_mismatch(display(expected), display(actual), context, span)
}

/// `TYPE_MISMATCH` for the integer literal `value` outside `kind`.
pub(crate) fn integer_out_of_range(
    kind: IntegerType,
    value: &str,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    let (minimum, maximum) = integer_range(kind);
    let decimal = parse_integer(value).map_or_else(|| value.to_owned(), |value| value.to_string());
    let range = bn_catalog::fill(
        "frontend",
        "msg.numeric_type_range",
        &[
            ("type", &crate::types::integer_type_name(kind)),
            ("minimum", &minimum),
            ("maximum", &maximum),
        ],
    );
    type_mismatch(range, decimal, context, span)
}

pub(crate) fn type_mismatch(
    expected: impl Into<String>,
    actual: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::TYPE_MISMATCH,
        vec![
            ("expected".into(), DiagnosticValue::Text(expected.into())),
            ("actual".into(), DiagnosticValue::Text(actual.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("type-mismatch diagnostic schema")
}

pub(crate) fn unreachable_code(context: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        DiagId::UNREACHABLE_CODE,
        vec![("context".into(), DiagnosticValue::Text(context.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("unreachable-code diagnostic schema")
}

pub(crate) fn duplicate_name(name: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        DiagId::DUPLICATE_NAME,
        vec![("name".into(), DiagnosticValue::Text(name.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("duplicate-name diagnostic schema")
}

pub(crate) fn undefined_name(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), DiagnosticValue::Text(name.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
}
