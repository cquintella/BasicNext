// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Stable codes for the members of an alternative type. A backend that tags
//! an alternative stores the code of the member it holds; because the code
//! depends only on the member, the order of an alternative's members does
//! not matter and widening an alternative (0.7.md, "Alternative types:
//! identity and assignment") keeps the tag.

use crate::{FloatType, IntegerType, Type};

/// Code of an object member (class, `STRUCT`, interface, HOST handle). Two
/// object members of one alternative share it; their class name tells them
/// apart at run time.
pub const OBJECT: u32 = 0x20;
/// Code of a function-value member.
pub const FUNCTION: u32 = 0x21;
/// Base of vector member codes: `VECTOR + code of the element`.
pub(crate) const VECTOR: u32 = 0x100;
/// Base of pointer member codes: `POINTER + code of the element`.
pub(crate) const POINTER: u32 = 0x200;

/// The code of `member`, or `None` for a type that is not a storable member
/// (an unresolved literal, a module, a nested alternative, a vector of
/// vectors).
#[must_use]
pub fn member_code(member: &Type) -> Option<u32> {
    let code = match member {
        Type::Integer(width) => match width {
            IntegerType::Byte => 0x01,
            IntegerType::Int8 => 0x02,
            IntegerType::Int16 => 0x03,
            IntegerType::Int32 => 0x04,
            IntegerType::Int64 => 0x05,
            IntegerType::UInt16 => 0x06,
            IntegerType::UInt32 => 0x07,
            IntegerType::UInt64 => 0x08,
        },
        Type::Float(FloatType::Float32) => 0x09,
        Type::Float(FloatType::Float64) => 0x0A,
        Type::Boolean => 0x0B,
        Type::String => 0x0C,
        Type::Null => 0x0D,
        Type::NotAvailable => 0x0E,
        Type::EndOfFile => 0x0F,
        Type::Named(name) | Type::TypeName(name) => named_code(name),
        Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. } => {
            if name == "Error" { 0x10 } else { OBJECT }
        }
        Type::Function { .. } => FUNCTION,
        Type::Vector { element, .. } => VECTOR + element_code(element)?,
        Type::Pointer { element, .. } => POINTER + element_code(element)?,
        _ => return None,
    };
    Some(code)
}

fn named_code(name: &str) -> u32 {
    match name {
        "Error" => 0x10,
        "DATE" => 0x11,
        "TIME" => 0x12,
        "TIMEZONE" => 0x13,
        _ => OBJECT,
    }
}

/// An element code fits below `VECTOR`, so vectors and pointers of vectors
/// have no code.
fn element_code(element: &Type) -> Option<u32> {
    member_code(element).filter(|code| *code < VECTOR)
}

#[cfg(test)]
#[path = "alternatives_tests.rs"]
mod tests;
