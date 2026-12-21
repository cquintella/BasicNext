// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Core task result classification at the interpreted and native boundaries.

use crate::{FloatType, IntegerType, Type};

/// Skip checking the result tag, as with a standalone AWAIT.
pub const DISCARD: i32 = -1;
const UNSUPPORTED: i32 = -2;

/// The primitive result tags shared with the callback ABI.
#[repr(i32)]
enum ScalarTag {
    Null = 0,
    Boolean = 1,
    Integer = 2,
    Float = 3,
    String = 4,
}

pub(super) fn scalar_tag(ty: &Type) -> Option<i32> {
    let mut values = match ty {
        Type::Alternative(arms) => arms.as_slice(),
        _ => std::slice::from_ref(ty),
    }
    .iter()
    .filter(|arm| !matches!(arm, Type::Named(name) if name == "Error"));
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let tag = match value {
        Type::Named(name) if name == "VOID" => ScalarTag::Null,
        Type::Boolean => ScalarTag::Boolean,
        Type::Integer(IntegerType::Int32) => ScalarTag::Integer,
        Type::Float(FloatType::Float64) => ScalarTag::Float,
        Type::String => ScalarTag::String,
        _ => return None,
    };
    Some(tag as i32)
}

/// The tag checked against the scalar callback result before it is handed off.
/// Nonnegative values use the scalar callback ABI's discriminants.
#[must_use]
pub fn expected_tag(ty: &Type) -> i32 {
    if *ty == Type::Unknown {
        DISCARD
    } else {
        scalar_tag(ty).unwrap_or(UNSUPPORTED)
    }
}
