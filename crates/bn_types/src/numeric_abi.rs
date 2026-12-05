// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The element-type codes the native reduction ABI passes for a numeric
//! vector (`value-memory-abi.md`). `bnc` writes them and the runtime reads
//! them, so both sides use this one table. A code is a position here and is
//! never reused.

use crate::{FloatType, IntegerType, Type};

/// The element type of a numeric vector or region.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumericElement {
    Integer(IntegerType),
    Float(FloatType),
}

const ELEMENTS: [NumericElement; 10] = [
    NumericElement::Integer(IntegerType::Byte),
    NumericElement::Integer(IntegerType::Int8),
    NumericElement::Integer(IntegerType::Int16),
    NumericElement::Integer(IntegerType::Int32),
    NumericElement::Integer(IntegerType::Int64),
    NumericElement::Integer(IntegerType::UInt16),
    NumericElement::Integer(IntegerType::UInt32),
    NumericElement::Integer(IntegerType::UInt64),
    NumericElement::Float(FloatType::Float32),
    NumericElement::Float(FloatType::Float64),
];

#[expect(
    clippy::expect_used,
    reason = "code tables have small fixed lengths fitting in i32"
)]
fn position_code(position: usize) -> i32 {
    i32::try_from(position).expect("the code tables are short")
}

impl NumericElement {
    /// The element type `ty` denotes, when it is an integer or floating type.
    #[must_use]
    pub const fn of(ty: &Type) -> Option<Self> {
        match ty {
            Type::Integer(kind) => Some(Self::Integer(*kind)),
            Type::Float(kind) => Some(Self::Float(*kind)),
            _ => None,
        }
    }

    /// The ABI code of this element type.
    ///
    /// # Panics
    ///
    /// Never: every element type is in the code table.
    #[expect(
        clippy::expect_used,
        reason = "every NumericElement variant is statically listed in ELEMENTS"
    )]
    #[must_use]
    pub fn code(self) -> i32 {
        position_code(
            ELEMENTS
                .iter()
                .position(|element| *element == self)
                .expect("every element type is in the table"),
        )
    }

    /// The element type an ABI code denotes.
    #[must_use]
    pub fn from_code(code: i32) -> Option<Self> {
        usize::try_from(code)
            .ok()
            .and_then(|position| ELEMENTS.get(position).copied())
    }
}
