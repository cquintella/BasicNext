//! Integer and float literals: parsing, range, fitting and constant folding.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn literal_type(literal: &Literal) -> Type {
    match literal {
        Literal::Integer(value) => Type::IntegerLiteral(value.clone()),
        Literal::Float(_) | Literal::Special(_) => Type::FloatLiteral,
        Literal::String(_) => Type::String,
        Literal::TypeName(_) => Type::Unknown,
        Literal::Boolean(_) => Type::Boolean,
        Literal::Null => Type::Null,
        Literal::NotAvailable => Type::NotAvailable,
        Literal::EndOfFile => Type::EndOfFile,
    }
}

pub(crate) fn integer_type(name: &str) -> Option<IntegerType> {
    match name {
        "BYTE" => Some(IntegerType::Byte),
        "INT8" => Some(IntegerType::Int8),
        "INT16" => Some(IntegerType::Int16),
        "INT32" | "INTEGER" => Some(IntegerType::Int32),
        "INT64" | "TIMESTAMP" => Some(IntegerType::Int64),
        "UINT16" => Some(IntegerType::UInt16),
        "UINT32" => Some(IntegerType::UInt32),
        "UINT64" => Some(IntegerType::UInt64),
        _ => None,
    }
}

pub(crate) fn float_type(name: &str) -> Option<FloatType> {
    match name {
        "FLOAT32" => Some(FloatType::Float32),
        "FLOAT64" | "FLOAT" => Some(FloatType::Float64),
        _ => None,
    }
}

pub(crate) fn integer_literal_fits(value: &str, target: IntegerType) -> bool {
    let parsed = parse_integer(value);
    let Some(value) = parsed else { return false };
    let (minimum, maximum) = integer_range(target);
    (minimum..=maximum).contains(&value)
}

pub(crate) fn integer_range(target: IntegerType) -> (i128, i128) {
    match target {
        IntegerType::Byte => (0, 255),
        IntegerType::Int8 => (-128, 127),
        IntegerType::Int16 => (-32_768, 32_767),
        IntegerType::Int32 => (-2_147_483_648, 2_147_483_647),
        IntegerType::Int64 => (i128::from(i64::MIN), i128::from(i64::MAX)),
        IntegerType::UInt16 => (0, 65_535),
        IntegerType::UInt32 => (0, 4_294_967_295),
        IntegerType::UInt64 => (0, i128::from(u64::MAX)),
    }
}

pub(crate) fn parse_integer(value: &str) -> Option<i128> {
    let (negative, value) = if let Some(rest) = value.strip_prefix('-') {
        (true, rest)
    } else {
        (false, value)
    };
    let parsed = if let Some(value) = value.strip_prefix("0b") {
        i128::from_str_radix(value, 2).ok()
    } else if let Some(value) = value.strip_prefix("0x") {
        i128::from_str_radix(value, 16).ok()
    } else {
        value.parse().ok()
    }?;
    Some(if negative { -parsed } else { parsed })
}

pub(crate) fn integer_literal_type_name(value: &str) -> &'static str {
    if let Some(parsed) = parse_integer(value) {
        if i128::from(i32::MIN) <= parsed && parsed <= i128::from(i32::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::Int32)
        } else if i128::from(i64::MIN) <= parsed && parsed <= i128::from(i64::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::Int64)
        } else if parsed <= i128::from(u64::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::UInt64)
        } else {
            crate::types::integer_type_name(crate::types::IntegerType::Int64)
        }
    } else {
        crate::types::integer_type_name(crate::types::IntegerType::Int32)
    }
}

pub(crate) fn constant_integer_from_type(ty: &Type) -> Option<i128> {
    let Type::IntegerLiteral(value) = ty else {
        return None;
    };
    parse_integer(value)
}

pub(crate) fn constant_integer(expression: &Expression) -> Option<i128> {
    crate::stack::guarded(|| constant_integer_unguarded(expression))
}

fn constant_integer_unguarded(expression: &Expression) -> Option<i128> {
    match &expression.kind {
        ExpressionKind::Literal(Literal::Integer(value)) => parse_integer(value),
        ExpressionKind::Unary { operator, operand } if operator == "Minus" => {
            constant_integer(operand)?.checked_neg()
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => fold_integer(operator, constant_integer(left)?, constant_integer(right)?),
        _ => None,
    }
}

/// The value of `left operator right` on two integer constants, or `None` when
/// the operator does not fold or the result leaves `i128`.
pub(crate) fn fold_integer(operator: &str, left: i128, right: i128) -> Option<i128> {
    match operator {
        "Plus" => left.checked_add(right),
        "Minus" => left.checked_sub(right),
        "Star" => left.checked_mul(right),
        "DIV" if right != 0 => left.checked_div_euclid(right),
        "Percent" if right != 0 => left.checked_rem_euclid(right),
        "AND" => Some(left & right),
        "OR" => Some(left | right),
        "XOR" => Some(left ^ right),
        "Power" if right >= 0 => left.checked_pow(u32::try_from(right).ok()?),
        "SHL" if (0..128).contains(&right) => left.checked_shl(u32::try_from(right).ok()?),
        "SHR" if (0..128).contains(&right) => left.checked_shr(u32::try_from(right).ok()?),
        _ => None,
    }
}

pub(crate) fn default_literal_type(ty: Type) -> Type {
    match ty {
        Type::IntegerLiteral(_) => Type::Integer(IntegerType::Int32),
        Type::FloatLiteral => Type::Float(FloatType::Float64),
        other => other,
    }
}

pub(crate) fn is_numeric(ty: &Type) -> bool {
    is_integer(ty) || is_float(ty)
}

pub(crate) fn is_integer(ty: &Type) -> bool {
    matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
        || matches!(ty, Type::Alternative(alternatives) if alternatives.iter().all(is_integer))
}

pub(crate) fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Float(_) | Type::FloatLiteral)
        || matches!(ty, Type::Alternative(alternatives) if alternatives.iter().all(is_float))
}

pub(crate) fn integer_literal(expression: &Expression) -> Option<i64> {
    let ExpressionKind::Literal(Literal::Integer(value)) = &expression.kind else {
        return None;
    };
    if let Some(value) = value.strip_prefix("0b") {
        i64::from_str_radix(value, 2).ok()
    } else if let Some(value) = value.strip_prefix("0x") {
        i64::from_str_radix(value, 16).ok()
    } else {
        value.parse().ok()
    }
}
