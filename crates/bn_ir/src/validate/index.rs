// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Which result type an `Index` may produce for a given object type.

use bn_types::Type;

use super::upcast::types_compatible;

/// Whether an alternative holds a pointer region whose element matches
/// `result`: `POINTER TO T OR NULL` and a general alternative with a
/// `POINTER TO T` member (`POINTER TO T[] OR Error`, the region fat pointer).
fn alternative_pointer_element(members: &[Type], result: &Type) -> bool {
    members.iter().any(|member| match member {
        Type::Pointer { element, .. } => types_compatible(element, result),
        _ => false,
    })
}

pub(super) fn index_result_matches(object: &Type, result: &Type) -> bool {
    match object {
        Type::Vector {
            element,
            dimensions,
        } => {
            let expected = if dimensions.len() > 1 {
                Type::Vector {
                    element: element.clone(),
                    dimensions: dimensions[1..].to_vec(),
                }
            } else {
                element.as_ref().clone()
            };
            types_compatible(&expected, result)
        }
        Type::Pointer { element, .. } => types_compatible(element, result),
        // A pointer-region alternative indexes as its pointer element. A value
        // typed exactly `NULL` falls through and is not indexable; the null
        // alternative is a runtime trap, not this type.
        Type::Alternative(members) => alternative_pointer_element(members, result),
        Type::String | Type::HostArgs => matches!(result, Type::String),
        // Lowering may preserve an unresolved synthesized value. Its concrete
        // index contract is checked once the producer's type is known.
        Type::Unknown => true,
        _ => false,
    }
}

/// As [`index_result_matches`], for a store through `count` indices: each one
/// but the last takes a row of the vector `object`.
pub(super) fn indexed_store_matches(object: &Type, count: usize, stored: &Type) -> bool {
    match object {
        Type::Vector {
            element,
            dimensions,
        } if (2..=dimensions.len()).contains(&count) => {
            let row = Type::Vector {
                element: element.clone(),
                dimensions: dimensions[count - 1..].to_vec(),
            };
            index_result_matches(&row, stored)
        }
        _ => index_result_matches(object, stored),
    }
}
