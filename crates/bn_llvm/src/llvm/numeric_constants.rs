// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Integer and float constants of the IR.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn integer_kind(ty: &Type) -> IntegerType {
    match ty {
        Type::Integer(kind) => *kind,
        Type::IntegerLiteral(_) => IntegerType::Int64,
        _ => IntegerType::Int32,
    }
}

/// The constant of an integer `value` in `llvm_ty`: its bit pattern read as a
/// signed number, as LLVM reads it. Never BN hex source (`0x…`), which LLVM
/// takes for a floating-point encoding.
pub(crate) fn integer_constant(
    value: i128,
    llvm_ty: &crate::ir::LlvmType,
) -> crate::ir::LlvmOperand {
    match llvm_ty.integer_bits() {
        Some(bits @ (8 | 16 | 32 | 64)) => crate::ir::LlvmOperand::int128(signed_bits(value, bits)),
        _ => crate::ir::LlvmOperand::int128(value),
    }
}

fn signed_bits(value: i128, bits: u32) -> i128 {
    let modulus = 1_i128 << bits;
    let normalized = value.rem_euclid(modulus);
    let sign = 1_i128 << (bits - 1);
    if normalized >= sign {
        normalized - modulus
    } else {
        normalized
    }
}

pub(crate) fn parse_integer(value: &str) -> Option<i128> {
    bn_types::literals::parse_integer(value)
}

pub(crate) fn parse_float_constant(value: &str) -> Option<f64> {
    match value {
        "NAN" | "nan" | "NaN" => Some(f64::NAN),
        "INF" | "inf" | "+INF" | "+inf" => Some(f64::INFINITY),
        "-INF" | "-inf" => Some(f64::NEG_INFINITY),
        _ => value.parse().ok(),
    }
}

/// The identity of floating-point addition, `-0.0`: `-0.0 + x` is `x` for
/// every `x`, both zeros included, while `+0.0 + -0.0` is `+0.0`. A float
/// constant or copy written as `fadd` with it, and a negation written as
/// `fsub` from it, keep the sign of zero (0.7.md, "Operators": IEEE 754).
pub(crate) fn float_additive_identity() -> crate::ir::LlvmOperand {
    crate::ir::LlvmOperand::float(-0.0)
}

/// The constant of a floating-point `value` of type `ty`; a `FLOAT32` value is
/// rounded to single precision first, as LLVM requires of a `float` constant.
/// LLVM reads a hexadecimal `float` constant in the 64-bit `double` encoding
/// (`LangRef`, "Simple Constants"), so the special values have one spelling for
/// both widths; a 32-bit pattern is rejected by clang.
#[allow(
    clippy::cast_possible_truncation,
    reason = "a FLOAT32 constant is rounded to single precision"
)]
pub(crate) fn float_constant(value: f64, ty: &Type) -> crate::ir::LlvmOperand {
    let value = match ty {
        Type::Float(FloatType::Float32) => f64::from(value as f32),
        _ => value,
    };
    crate::ir::LlvmOperand::float(value)
}

#[cfg(test)]
#[path = "numeric_constants_tests.rs"]
mod tests;
