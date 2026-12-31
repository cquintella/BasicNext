// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If applicable, see the MPL-2.0 license.

//! Upcast and signature compatibility validation for calls and returns.

use crate::Module;
use bn_types::Type;

/// Determines whether an actual argument type is compatible with the expected parameter type,
/// taking into account nominal upcasting (`ClassModel::is_upcast`).
#[must_use]
pub(crate) fn call_types_compatible_with_module(
    module: &Module,
    actual: &Type,
    expected: &Type,
) -> bool {
    call_types_compatible_inner(Some(module), actual, expected)
}

/// Compatibility without module context (no nominal upcast): the rule the
/// validator tests pin.
#[cfg(test)]
pub fn call_types_compatible(actual: &Type, expected: &Type) -> bool {
    call_types_compatible_inner(None, actual, expected)
}

fn call_types_compatible_inner(module: Option<&Module>, actual: &Type, expected: &Type) -> bool {
    if types_compatible(actual, expected)
        || alternative_widens(actual, expected)
        || (is_numeric_type(actual) && is_numeric_type(expected))
    {
        return true;
    }

    if module.is_some_and(|module| upcast_compatible(module, actual, expected)) {
        return true;
    }

    // Standard-library reduction calls use a scalar declaration type for
    // the overloaded one-vector form. Semantic analysis has already
    // restricted that form to the catalogued reduction functions; the IR
    // handoff preserves the numeric element/result contract here.
    if matches!(
        actual,
        Type::Vector { element, dimensions }
            if dimensions.len() == 1
                && is_numeric_type(element)
                && is_numeric_type(expected)
    ) {
        return true;
    }

    if let (
        Type::Vector {
            element: actual_element,
            dimensions: actual_dimensions,
        },
        Type::Vector {
            element: expected_element,
            dimensions: expected_dimensions,
        },
    ) = (actual, expected)
        && call_types_compatible_inner(module, actual_element, expected_element)
        && actual_dimensions.len() == expected_dimensions.len()
        && actual_dimensions.iter().zip(expected_dimensions).all(
            |(actual_dimension, expected_dimension)| {
                actual_dimension == expected_dimension
                    || *actual_dimension == bn_types::RUNTIME_DIMENSION
                    || *expected_dimension == bn_types::RUNTIME_DIMENSION
            },
        )
    {
        return true;
    }

    false
}

/// The store rule: `assignment_types_compatible`, or a vector of objects into a
/// vector of a base class or an interface.
pub(crate) fn store_compatible(module: &Module, actual: &Type, expected: &Type) -> bool {
    assignment_types_compatible(actual, expected) || upcast_compatible(module, actual, expected)
}

/// The vector-literal element rule: the element type, or a class that reaches
/// it.
pub(crate) fn element_compatible(module: &Module, actual: &Type, expected: &Type) -> bool {
    types_compatible(actual, expected) || upcast_compatible(module, actual, expected)
}

/// A value that reaches the slot only through the class model: a class into
/// an ancestor or an interface it implements, into an alternative carrying one
/// of those types, or a vector of such values into a vector of the same
/// dimensions. Numbers are not widened here: a numeric store or element keeps
/// the strict rule.
pub(crate) fn upcast_compatible(module: &Module, actual: &Type, expected: &Type) -> bool {
    if is_upcast(module, actual, expected) {
        return true;
    }
    if let Type::Alternative(expected_members) = expected {
        return match actual {
            Type::Alternative(actual_members) => actual_members.iter().all(|member| {
                expected_members.iter().any(|target| {
                    assignment_types_compatible(member, target)
                        || upcast_compatible(module, member, target)
                })
            }),
            other => expected_members
                .iter()
                .any(|target| upcast_compatible(module, other, target)),
        };
    }
    matches!(
        (actual, expected),
        (
            Type::Vector {
                element: actual_element,
                dimensions: actual_dimensions,
            },
            Type::Vector {
                element: expected_element,
                dimensions: expected_dimensions,
            },
        ) if (types_compatible(actual_element, expected_element)
            || upcast_compatible(module, actual_element, expected_element))
            && actual_dimensions.len() == expected_dimensions.len()
            && actual_dimensions.iter().zip(expected_dimensions).all(
                |(actual_dimension, expected_dimension)| {
                    actual_dimension == expected_dimension
                        || *actual_dimension == bn_types::RUNTIME_DIMENSION
                        || *expected_dimension == bn_types::RUNTIME_DIMENSION
                },
            )
    )
}

/// Whether `actual` is a class whose ancestors or their interfaces include the
/// nominal type `expected` (`ClassModel::is_upcast`). Shared by the argument
/// and result boundaries.
#[must_use]
pub(crate) fn is_upcast(module: &Module, actual: &Type, expected: &Type) -> bool {
    matches!(
        (nominal_name(actual), nominal_name(expected)),
        (Some(actual), Some(expected)) if module.class_model.is_upcast(&actual, &expected)
    )
}

fn nominal_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) => Some(name.clone()),
        Type::ImportedNamed { module, name } => Some(format!("#{}.{}", module.0, name)),
        _ => None,
    }
}

fn is_numeric_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(_) | Type::IntegerLiteral(_) | Type::Float(_) | Type::FloatLiteral
    )
}

fn is_void_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "VOID")
}

pub(crate) fn alternative_widens(actual: &Type, expected: &Type) -> bool {
    matches!(
        (actual, expected),
        (Type::Alternative(members), Type::Alternative(accepted))
            if members
                .iter()
                .all(|member| accepted.iter().any(|option| types_compatible(member, option)))
    )
}

fn alternative_sets_compatible(actual: &[Type], expected: &[Type]) -> bool {
    actual.len() == expected.len()
        && actual.iter().all(|actual_option| {
            expected
                .iter()
                .any(|expected_option| types_compatible(actual_option, expected_option))
        })
        && expected.iter().all(|expected_option| {
            actual
                .iter()
                .any(|actual_option| types_compatible(actual_option, expected_option))
        })
}

pub(crate) fn types_compatible(actual: &Type, expected: &Type) -> bool {
    actual == expected
        || matches!(
            (actual, expected),
            (Type::ImportedNamed { name: actual, .. }, Type::Named(expected))
                | (Type::Named(expected), Type::ImportedNamed { name: actual, .. })
                if expected.rsplit('.').next() == Some(actual.as_str())
        )
        || matches!(
            (actual, expected),
            (
                Type::ImportedNamed { name: actual_name, .. },
                Type::ImportedNamed {
                    name: expected_name,
                    ..
                }
            ) if actual_name == expected_name
        )
        || matches!(
            (actual, expected),
            (Type::Alternative(actual_options), Type::Alternative(expected_options))
                if alternative_sets_compatible(actual_options, expected_options)
        )
        || matches!(
            (actual, expected),
            (Type::IntegerLiteral(_), Type::Integer(_))
        )
        || matches!((actual, expected), (Type::FloatLiteral, Type::Float(_)))
        || matches!((actual, expected), (Type::Pointer { .. }, Type::Named(name)) if name == "POINTER")
        || matches!(
            (actual, expected),
            (
                Type::Pointer {
                    element: actual_element,
                    length: actual_length,
                },
                Type::Pointer {
                    element: expected_element,
                    length: expected_length,
                }
            ) if is_void_type(actual_element)
                || is_void_type(expected_element)
                || (types_compatible(actual_element, expected_element)
                    && (actual_length == expected_length
                        || matches!(expected_length, bn_types::PointerLength::Dynamic)))
        )
        || matches!(expected, Type::Alternative(options) if options.iter().any(|option| types_compatible(actual, option)))
        || matches!(
            (actual, expected),
            (
                Type::Vector {
                    element: actual_element,
                    dimensions: actual_dimensions,
                },
                Type::Vector {
                    element: expected_element,
                    dimensions: expected_dimensions,
                }
            ) if types_compatible(actual_element, expected_element)
                && actual_dimensions.len() == expected_dimensions.len()
                && actual_dimensions.iter().zip(expected_dimensions).all(
                    |(actual_dimension, expected_dimension)| {
                        actual_dimension == expected_dimension
                            || *actual_dimension == bn_types::RUNTIME_DIMENSION
                            || *expected_dimension == bn_types::RUNTIME_DIMENSION
                    }
                )
        )
        || function_types_compatible(actual, expected)
        || matches!(
            (actual, expected),
            (
                Type::Pointer { element: actual_element, .. },
                Type::Vector {
                    element: expected_element,
                    dimensions,
                }
            ) if dimensions.len() == 1
                && ((is_numeric_type(actual_element) && is_numeric_type(expected_element))
                    || (**actual_element == Type::String && **expected_element == Type::String))
        )
}

fn function_types_compatible(actual: &Type, expected: &Type) -> bool {
    let (
        Type::Function {
            parameters: actual_parameters,
            return_type: actual_return,
        },
        Type::Function {
            parameters: expected_parameters,
            return_type: expected_return,
        },
    ) = (actual, expected)
    else {
        return false;
    };
    actual_parameters.len() == expected_parameters.len()
        && actual_parameters
            .iter()
            .zip(expected_parameters)
            .all(|(a, b)| types_compatible(a, b) && types_compatible(b, a))
        && types_compatible(actual_return, expected_return)
        && types_compatible(expected_return, actual_return)
}

fn is_named_value_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(_) | Type::ImportedNamed { .. })
}

/// The store rule without the class model: equal or widening types, and a
/// named value into a named slot (semantic analysis checked that class
/// relation). A vector of objects stored into a vector of a base class or an
/// interface needs the class model: `upcast_compatible`.
pub(crate) fn assignment_types_compatible(actual: &Type, expected: &Type) -> bool {
    matches!(actual, Type::Unknown) || matches!(expected, Type::Unknown)
        || types_compatible(actual, expected)
        || alternative_widens(actual, expected)
        || (is_named_value_type(actual) && is_named_value_type(expected))
        // Pointer length is a runtime invariant: allocation can produce a
        // dynamic length that a fixed destination checks when stored. The
        // validator still requires compatible element types.
        || matches!(
            (actual, expected),
            (
                Type::Pointer {
                    element: actual_element,
                    ..
                },
                Type::Pointer {
                    element: expected_element,
                    ..
                }
            ) if types_compatible(actual_element, expected_element)
        )
}

#[cfg(test)]
#[path = "upcast_tests.rs"]
mod tests;
