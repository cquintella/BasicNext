// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Which declared alternative a numeric literal takes (0.7.md, "Numeric
//! literals in alternative types"). Semantic analysis accepts or rejects the
//! store with it; the backends store the value as that alternative.

use crate::{FloatType, IntegerType, Type};

/// The value of an integer literal as written: `0b` binary, `0x` hexadecimal,
/// else decimal. `None` when it does not fit `i128` or is malformed. The
/// interpreter and constant folding read literals through it.
#[must_use]
pub fn parse_integer(text: &str) -> Option<i128> {
    if let Some(digits) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        i128::from_str_radix(digits, 2).ok()
    } else if let Some(digits) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        i128::from_str_radix(digits, 16).ok()
    } else {
        text.parse().ok()
    }
}

/// The value of an integer literal with an optional leading `-`, read as
/// [`parse_integer`] reads the digits. `None` when it does not fit `i128` or
/// is malformed.
#[must_use]
pub fn parse_signed_integer(text: &str) -> Option<i128> {
    let (negative, digits) = text
        .strip_prefix('-')
        .map_or((false, text), |digits| (true, digits));
    let magnitude = parse_integer(digits)?;
    if negative {
        magnitude.checked_neg()
    } else {
        Some(magnitude)
    }
}

/// Integer literal `text` (optionally negative) as the text of a
/// floating-point literal of `kind`, when its value is exactly representable
/// in `kind`. A literal takes the floating-point type it meets only when it
/// fits (0.7.md, "Numeric operands"; for bindings, "Integer literals for
/// floating-point bindings (C2)"). `None` when it does not fit or is
/// malformed.
#[must_use]
pub fn integer_literal_as_float(text: &str, kind: FloatType) -> Option<String> {
    let value = parse_signed_integer(text)?;
    // Round-trip through the target width: equal only when no bits were lost.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "round-trip test specifically checks whether casting loses precision or truncates"
    )]
    let exact = match kind {
        FloatType::Float32 => (value as f32) as i128 == value,
        FloatType::Float64 => (value as f64) as i128 == value,
    };
    exact.then(|| format!("{value}.0"))
}

/// Integer or floating point: the class a numeric literal belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumericClass {
    Integer,
    Float,
}

impl NumericClass {
    /// The class of a literal type (`IntegerLiteral`, `FloatLiteral`).
    #[must_use]
    pub const fn of_literal(ty: &Type) -> Option<Self> {
        match ty {
            Type::IntegerLiteral(_) => Some(Self::Integer),
            Type::FloatLiteral => Some(Self::Float),
            _ => None,
        }
    }

    /// `INTEGER` (`INT32`) or `FLOAT` (`FLOAT64`).
    #[must_use]
    pub(crate) const fn default_type(self) -> Type {
        match self {
            Self::Integer => Type::Integer(IntegerType::Int32),
            Self::Float => Type::Float(FloatType::Float64),
        }
    }

    const fn contains(self, ty: &Type) -> bool {
        matches!(
            (self, ty),
            (Self::Integer, Type::Integer(_)) | (Self::Float, Type::Float(_))
        )
    }
}

/// The alternative a literal of `class` takes in `alternatives`: its default
/// type when declared, else the only alternative of its class, else none
/// (the store is a `TYPE_MISMATCH`).
#[must_use]
pub fn numeric_alternative(alternatives: &[Type], class: NumericClass) -> Option<&Type> {
    let default = class.default_type();
    if let Some(found) = alternatives.iter().find(|ty| **ty == default) {
        return Some(found);
    }
    let mut same_class = alternatives.iter().filter(|ty| class.contains(ty));
    match (same_class.next(), same_class.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

#[cfg(test)]
#[path = "literals_tests.rs"]
mod tests;
