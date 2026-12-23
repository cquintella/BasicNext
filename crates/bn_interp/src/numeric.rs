// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_diag::Diagnostic;
use bn_source::Span;
use bn_types::{FloatType, IntegerType, Type};

use super::{Value, runtime_error, type_mismatch};

/// # Errors
///
/// Returns `TYPE_MISMATCH` when the value is not an integer.
pub fn integer(value: &Value, span: Span) -> Result<(i128, IntegerType), Diagnostic> {
    let Value::Integer(value, kind) = value else {
        return Err(super::type_mismatch(
            "integral value",
            "non-integral value",
            "integer operation",
            span,
        ));
    };
    Ok((*value, *kind))
}

/// # Errors
///
/// Returns `TYPE_MISMATCH` when the value is not a `BOOLEAN`.
pub fn boolean(value: &Value, span: Span) -> Result<bool, Diagnostic> {
    let Value::Boolean(value) = value else {
        return Err(super::type_mismatch(
            "BOOLEAN",
            "non-BOOLEAN value",
            "boolean operation",
            span,
        ));
    };
    Ok(*value)
}

/// # Errors
///
/// Returns `TYPE_MISMATCH` when the value is not numeric.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn number_as_float(value: &Value, span: Span) -> Result<f64, Diagnostic> {
    match value {
        Value::Integer(value, _) => Ok(*value as f64),
        Value::Float(value, kind) => Ok(match kind {
            FloatType::Float32 => f64::from(*value as f32),
            FloatType::Float64 => *value,
        }),
        _ => Err(super::type_mismatch(
            "numeric value",
            "non-numeric value",
            "numeric operation",
            span,
        )),
    }
}

#[must_use]
pub fn parse_val(text: &str) -> f64 {
    bn_core_text::parse_val(text)
}

pub(super) fn is_float_value(value: &Value) -> bool {
    matches!(value, Value::Float(_, _))
}

pub(super) fn integer_kind(ty: &Type) -> Option<IntegerType> {
    match ty {
        Type::Integer(kind) => Some(*kind),
        _ => None,
    }
}

pub(super) fn float_kind(ty: &Type) -> FloatType {
    match ty {
        Type::Float(kind) => *kind,
        _ => FloatType::Float64,
    }
}

#[allow(clippy::cast_possible_truncation)]
pub(super) fn float_value(value: f64, kind: FloatType) -> Value {
    Value::Float(
        match kind {
            FloatType::Float32 => f64::from(value as f32),
            FloatType::Float64 => value,
        },
        kind,
    )
}

pub(super) fn integer_width(kind: IntegerType) -> u8 {
    kind.width()
}

pub(super) fn parse_integer(value: &str) -> Option<i128> {
    bn_types::literals::parse_integer(value)
}

pub(super) fn parse_float(value: &str) -> f64 {
    match value {
        "NAN" => f64::NAN,
        "INF" => f64::INFINITY,
        "-INF" => f64::NEG_INFINITY,
        _ => value.parse().expect("validated FLOAT literal"),
    }
}

pub(super) fn exit_code(code: i128, span: Span) -> Result<u8, Diagnostic> {
    u8::try_from(code).map_err(|_| {
        runtime_error(
            bn_diag::DiagId::INVALID_EXIT_CODE,
            bn_diag::trap_texts::EXIT_CODE_RANGE,
            span,
        )
    })
}

pub(super) fn ordered<T: Ord>(
    operator: bn_ir::BinaryOp,
    left: &T,
    right: &T,
    span: Span,
) -> Result<Value, Diagnostic> {
    match operator {
        bn_ir::BinaryOp::Less => Ok(Value::Boolean(left < right)),
        bn_ir::BinaryOp::LessEqual => Ok(Value::Boolean(left <= right)),
        bn_ir::BinaryOp::Greater => Ok(Value::Boolean(left > right)),
        bn_ir::BinaryOp::GreaterEqual => Ok(Value::Boolean(left >= right)),
        _ => Err(type_mismatch(
            "ordered comparison operator",
            operator.as_str(),
            "numeric ordered comparison",
            span,
        )),
    }
}
