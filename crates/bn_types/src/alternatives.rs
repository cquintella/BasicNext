// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Stable codes for the members of an alternative type. A backend that tags
//! an alternative stores the code of the member it holds; because the code
//! depends only on the member, the order of an alternative's members does
//! not matter and widening an alternative (0.7.md, "Alternative types:
//! identity and assignment") keeps the tag of a member that both have.

use crate::{Dimension, FloatType, IntegerType, Type, dimensions_accept};

/// Code of an object member (class, `STRUCT`, interface, HOST handle). Two
/// object members of one alternative share it; their class name tells them
/// apart at run time.
pub const OBJECT: u32 = 0x20;
/// Code of a function-value member.
pub const FUNCTION: u32 = 0x21;
/// Base of vector member codes: `VECTOR + code of the element`, with the code of
/// the dimensions above them.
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
        Type::ImportedNamed { .. } | Type::ImportedTypeName { .. } => OBJECT,
        Type::Function { .. } => FUNCTION,
        Type::Vector {
            element,
            dimensions,
        } => VECTOR + element_code(element)? + (shape_code(dimensions) << SHAPE_SHIFT),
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

/// The bits of a member code below those of the dimensions of a vector.
const SHAPE_SHIFT: u32 = 10;
/// Shape codes fill the 22 bits above `SHAPE_SHIFT`: two that tell the form, and
/// 20 of content.
const CONTENT_BITS: u32 = 20;
const ONE_LENGTH: u32 = 1 << CONTENT_BITS;
const TWO_LENGTHS: u32 = 2 << CONTENT_BITS;
const DIGEST: u32 = 3 << CONTENT_BITS;
/// The bits of each of two lengths; all set for one known at run time.
const PAIR_BITS: u32 = CONTENT_BITS / 2;
const PAIR_RUNTIME: u32 = (1 << PAIR_BITS) - 1;

/// The code of the dimensions of a vector. Every dimension known only at run
/// time has one code. The usual shapes have a code of their own; the others share
/// those of a digest, and an alternative with two members of one code is one
/// that a backend refuses.
fn shape_code(dimensions: &[Dimension]) -> u32 {
    let pair = |dimension: &Dimension| match dimension.fixed() {
        None => Some(PAIR_RUNTIME),
        Some(length) => u32::try_from(length)
            .ok()
            .filter(|length| *length < PAIR_RUNTIME),
    };
    let exact = match dimensions {
        [] => Some(0),
        [only] => only.fixed().map_or(Some(0), |length| {
            u32::try_from(length)
                .ok()
                .filter(|length| *length < ONE_LENGTH)
                .map(|length| ONE_LENGTH | length)
        }),
        [first, second] => pair(first)
            .zip(pair(second))
            .map(|(first, second)| TWO_LENGTHS | first << PAIR_BITS | second),
        _ => None,
    };
    exact.unwrap_or_else(|| DIGEST | digest(dimensions))
}

/// FNV-1a over the lengths, folded to `CONTENT_BITS`.
fn digest(dimensions: &[Dimension]) -> u32 {
    let mut hash = 0x811c_9dc5_u32;
    for dimension in dimensions {
        let (known, length) = dimension.fixed().map_or((0, 0), |length| (1_u8, length));
        for byte in std::iter::once(known).chain(length.to_le_bytes()) {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
    }
    (hash ^ (hash >> CONTENT_BITS)) & (ONE_LENGTH - 1)
}

/// The `member_code` of a vector without that of its dimensions.
#[must_use]
pub const fn element_part(code: u32) -> u32 {
    code & ((1 << SHAPE_SHIFT) - 1)
}

/// Whether `left` and `right` are vectors whose elements have one code.
fn same_elements(left: &Type, right: &Type) -> bool {
    matches!((left, right), (Type::Vector { .. }, Type::Vector { .. }))
        && member_code(left).map(element_part) == member_code(right).map(element_part)
}

/// Whether the alternative `members` has several vectors of one element code,
/// which the elements of a value do not tell apart.
#[must_use]
pub fn has_same_element_vectors(members: &[Type]) -> bool {
    members.iter().enumerate().any(|(index, member)| {
        members[index + 1..]
            .iter()
            .any(|other| same_elements(member, other))
    })
}

/// The member of `to` that a vector of type `from` is stored as (0.7.md,
/// "Testing a vector"): the one with its dimensions, or else the one whose
/// computed dimensions take it, with the fewest of them. `None` when `from` is
/// no vector, or no member takes it.
#[must_use]
pub fn member_taking<'a>(from: &Type, to: &'a [Type]) -> Option<&'a Type> {
    let Type::Vector {
        element,
        dimensions: held,
    } = from
    else {
        return None;
    };
    to.iter()
        .filter(|member| same_elements(from, member))
        .filter_map(|member| {
            let Type::Vector {
                element: declared,
                dimensions,
            } = member
            else {
                return None;
            };
            dimensions_accept(dimensions, held).then(|| {
                let runtime: Vec<bool> = dimensions.iter().map(|one| one.is_runtime()).collect();
                let loose = runtime
                    .iter()
                    .zip(held)
                    .filter(|(runtime, held)| **runtime && !held.is_runtime())
                    .count();
                ((element != declared, loose, runtime), member)
            })
        })
        .min_by(|(left, _), (right, _)| left.cmp(right))
        .map(|(_, member)| member)
}

/// The alternative in whose members `=` of `left` and `right` compares their
/// vectors: the one that takes those of the other operand.
#[must_use]
pub fn compared_members<'a>(left: &'a Type, right: &'a Type) -> Option<&'a [Type]> {
    match (left, right) {
        (Type::Alternative(members), other) if takes_vectors(other, members) => Some(members),
        (_, Type::Alternative(members)) | (Type::Alternative(members), _) => Some(members),
        _ => None,
    }
}

/// Whether each vector that a value of type `from` may be has a member of `to`.
fn takes_vectors(from: &Type, to: &[Type]) -> bool {
    options(from)
        .iter()
        .filter(|option| matches!(option, Type::Vector { .. }))
        .all(|option| member_taking(option, to).is_some())
}

/// Whether `=` compares the alternative `held` as the vector `other`: each member
/// is a vector that `other` takes, and `other` is the type of none of them.
#[must_use]
pub fn is_compared_as_vector(held: &Type, other: &Type) -> bool {
    let Type::Alternative(members) = held else {
        return false;
    };
    member_taking(other, members).is_none()
        && members
            .iter()
            .all(|member| member_taking(member, std::slice::from_ref(other)).is_some())
}

/// The members of `ty`: those of an alternative, or the type itself.
#[must_use]
pub fn options(ty: &Type) -> &[Type] {
    match ty {
        Type::Alternative(members) => members,
        single => std::slice::from_ref(single),
    }
}

#[cfg(test)]
#[path = "alternatives_tests.rs"]
mod tests;
