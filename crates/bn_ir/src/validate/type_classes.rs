// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Classes of types that the instruction checks ask about.

use bn_types::Type;

pub(super) fn is_numeric_pair(left: &Type, right: &Type) -> bool {
    is_numeric_type(left) && is_numeric_type(right)
}

pub(super) fn is_integer_pair(left: &Type, right: &Type) -> bool {
    is_integer_type(left) && is_integer_type(right)
}

pub(super) fn is_numeric_type(ty: &Type) -> bool {
    is_integer_type(ty) || is_float_type(ty)
}

pub(super) fn is_integer_type(ty: &Type) -> bool {
    matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
}

pub(super) fn is_float_type(ty: &Type) -> bool {
    matches!(ty, Type::Float(_) | Type::FloatLiteral)
}

pub(super) fn is_boolean_type(ty: &Type) -> bool {
    matches!(ty, Type::Boolean)
}

pub(super) fn is_string_type(ty: &Type) -> bool {
    matches!(ty, Type::String)
}

pub(super) fn is_type_test_type(ty: &Type) -> bool {
    matches!(ty, Type::TypeName(_) | Type::ImportedTypeName { .. })
}

pub(super) fn contains_named_type(ty: &Type, name: &str) -> bool {
    match ty {
        Type::Named(actual) | Type::TypeName(actual) => actual == name,
        Type::ImportedNamed { name: actual, .. } | Type::ImportedTypeName { name: actual, .. } => {
            actual == name
        }
        Type::Alternative(options) => options
            .iter()
            .any(|option| contains_named_type(option, name)),
        _ => false,
    }
}
