// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Constants of the source, of `HOST` and of the limits, as IR constants.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn constant(literal: &Literal) -> Constant {
    match literal {
        Literal::Integer(value) => Constant::Integer(value.clone()),
        Literal::Float(value) | Literal::Special(value) => Constant::Float(value.clone()),
        Literal::String(value) => Constant::String(value.clone()),
        Literal::TypeName(value) => Constant::Type(value.clone()),
        Literal::Boolean(value) => Constant::Boolean(*value),
        Literal::Null => Constant::Null,
        Literal::NotAvailable => Constant::NotAvailable,
        Literal::EndOfFile => Constant::EndOfFile,
    }
}

/// The IR constant of `literal` as analysis typed it: an integer literal that
/// took a floating-point operand's type (0.7.md, "Numeric operands") is that
/// floating-point value.
pub(crate) fn typed_literal_constant(literal: &Literal, ty: &Type) -> Constant {
    if let (Literal::Integer(text), Type::Float(kind)) = (literal, ty)
        && let Some(float_text) = crate::types::literals::integer_literal_as_float(text, *kind)
    {
        return Constant::Float(float_text);
    }
    constant(literal)
}

/// The one constant of an operation on integer constants that analysis
/// checked against its destination (its type is still the literal), or
/// gave a floating-point operand's type (0.7.md, "Integer constants without
/// a destination", "Numeric operands"). An operation settled to `INT32`
/// is not folded: it runs, and its overflow stops the program.
pub(crate) fn folded_constant(expression: &Expression, ty: &Type) -> Option<Constant> {
    if !matches!(
        expression.kind,
        ExpressionKind::Unary { .. } | ExpressionKind::Binary { .. }
    ) {
        return None;
    }
    match ty {
        Type::IntegerLiteral(value) => Some(Constant::Integer(value.clone())),
        Type::Float(kind) => {
            let value = crate::semantic::constant_integer(expression)?.to_string();
            crate::types::literals::integer_literal_as_float(&value, *kind).map(Constant::Float)
        }
        _ => None,
    }
}

pub(crate) fn module_constant(value: &crate::semantic::ConstantValue) -> Constant {
    match value {
        crate::semantic::ConstantValue::Integer(value) => Constant::Integer(value.clone()),
        crate::semantic::ConstantValue::Float(value) => Constant::Float(value.clone()),
        crate::semantic::ConstantValue::String(value) => Constant::String(value.clone()),
        crate::semantic::ConstantValue::Boolean(value) => Constant::Boolean(*value),
        crate::semantic::ConstantValue::Null => Constant::Null,
        crate::semantic::ConstantValue::NotAvailable => Constant::NotAvailable,
        crate::semantic::ConstantValue::EndOfFile => Constant::EndOfFile,
    }
}

pub(crate) fn host_capability_constant(name: &str, span: Span) -> Result<Constant, Diagnostic> {
    match name {
        "Args" => Ok(Constant::HostArgs),
        "Console" => Ok(Constant::HostConsole),
        "Clock" | "Random" | "FileSystem" | "Net" | "Exec" | "Env" => {
            Ok(Constant::Type(format!("HOST.{name}")))
        }
        "NativeHandle" => Ok(Constant::Type(bn_types::HOST_NATIVE_HANDLE.into())),
        "Config" => Ok(Constant::Type(bn_types::HOST_CONFIG.into())),
        "Keyboard" => Ok(Constant::Type(bn_catalog::keyboard::CAPABILITY.into())),
        "NumProcs" => Ok(Constant::Function("HOST.NumProcs".into())),
        _ => Err(ir_error(format!("HOST.{name} cannot be lowered"), span)),
    }
}

/// The value of an `INTEGER` member of a HOST capability: an open mode or a
/// portable error code from one table in `bn_types::error_codes`.
pub(crate) fn capability_constant(object_type: &Type, name: &str) -> Option<Constant> {
    let value = match object_type {
        Type::HostFileSystem => match name {
            "READ" => 0,
            "WRITE" => 1,
            "APPEND" => 2,
            _ => {
                bn_types::error_codes::fs::ALL
                    .iter()
                    .find(|(code, _)| *code == name)?
                    .1
            }
        },
        Type::HostNet => {
            bn_types::error_codes::net::ALL
                .iter()
                .find(|(code, _)| *code == name)?
                .1
        }
        Type::HostExec => {
            bn_types::error_codes::exec::ALL
                .iter()
                .find(|(code, _)| *code == name)?
                .1
        }
        Type::HostEnv => {
            bn_types::error_codes::env::ALL
                .iter()
                .find(|(code, _)| *code == name)?
                .1
        }
        Type::HostConfig => {
            bn_types::error_codes::config::ALL
                .iter()
                .find(|(code, _)| *code == name)?
                .1
        }
        Type::HostKeyboard => {
            crate::host_spec::keyboard_constants()
                .iter()
                .find(|(code, _)| *code == name)?
                .1
        }
        _ => return None,
    };
    Some(Constant::Integer(value.to_string()))
}

/// The `MIN_`/`MAX_` integer constants and the type whose range they read
/// ([`bn_types::IntegerType::range`]).
const INTEGER_LIMITS: &[(&str, &str, bn_types::IntegerType)] = &[
    ("MIN_BYTE", "MAX_BYTE", bn_types::IntegerType::Byte),
    ("MIN_INT8", "MAX_INT8", bn_types::IntegerType::Int8),
    ("MIN_INT16", "MAX_INT16", bn_types::IntegerType::Int16),
    ("MIN_INTEGER", "MAX_INTEGER", bn_types::IntegerType::Int32),
    ("MIN_INT32", "MAX_INT32", bn_types::IntegerType::Int32),
    ("MIN_INT64", "MAX_INT64", bn_types::IntegerType::Int64),
    (
        "MIN_TIMESTAMP",
        "MAX_TIMESTAMP",
        bn_types::IntegerType::Int64,
    ),
    ("MIN_UINT16", "MAX_UINT16", bn_types::IntegerType::UInt16),
    ("MIN_UINT32", "MAX_UINT32", bn_types::IntegerType::UInt32),
    ("MIN_UINT64", "MAX_UINT64", bn_types::IntegerType::UInt64),
];

pub(crate) fn math_constant(name: &str) -> Option<Constant> {
    for (minimum, maximum, kind) in INTEGER_LIMITS {
        let (low, high) = kind.range();
        if name == *minimum {
            return Some(Constant::Integer(low.to_string()));
        }
        if name == *maximum {
            return Some(Constant::Integer(high.to_string()));
        }
    }
    let value = match name {
        "MAX_FLOAT32" => Constant::Float("3.4028234663852886e38".into()),
        "MIN_FLOAT32" => Constant::Float("-3.4028234663852886e38".into()),
        "MIN_POSITIVE_FLOAT32" => Constant::Float("1.1754943508222875e-38".into()),
        "MAX_FLOAT" | "MAX_FLOAT64" => Constant::Float("1.7976931348623157e308".into()),
        "MIN_FLOAT" | "MIN_FLOAT64" => Constant::Float("-1.7976931348623157e308".into()),
        "MIN_POSITIVE_FLOAT" | "MIN_POSITIVE_FLOAT64" => {
            Constant::Float("2.2250738585072014e-308".into())
        }
        _ => return None,
    };
    Some(value)
}

/// The library class that repeats the range constants as `STATIC` fields.
pub(crate) const LIMITS_CLASS: &str = "Limits";

/// True for what owns the folded range constants: a standard library module
/// itself (`M.MAX_FLOAT`) or its `Limits` class (`M.Limits.MAX_FLOAT`), which
/// collapse to the same constant without storage.
pub(crate) fn is_limits_constant_owner(model: &SemanticModel, owner: &Type) -> bool {
    match owner {
        Type::Module(module) => model.standard_modules.contains(module),
        Type::ImportedTypeName { module, name } => {
            name == LIMITS_CLASS && model.standard_modules.contains(module)
        }
        _ => false,
    }
}
