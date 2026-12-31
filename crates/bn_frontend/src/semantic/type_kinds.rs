//! Predicates and compatibility rules over types.

#![allow(clippy::wildcard_imports)]
use super::*;
use bn_types::literals::{NumericClass, numeric_alternative};

/// The canonical type a HOST capability alias names: `Net.Address` through
/// `IMPORT HOST.Net AS Net` is `HOST.Net.Address`, and `Disk.File` through
/// `IMPORT HOST.FileSystem AS Disk` is `FS.File`, whatever the alias. One rule
/// for the entry program and for the signatures an imported module exports,
/// so both name one type identity.
pub(crate) fn canonical_host_member_type(capability: &Type, exported: &str) -> Option<Type> {
    match capability {
        Type::HostNet => Some(Type::Named(format!("HOST.Net.{exported}"))),
        Type::HostExec => Some(Type::Named(format!("HOST.Exec.{exported}"))),
        Type::HostEnv => Some(Type::Named(format!("HOST.Env.{exported}"))),
        Type::HostFileSystem if exported == "File" => Some(Type::Named("FS.File".into())),
        _ => None,
    }
}

pub(crate) fn requires_initializer(reference: &TypeReference) -> bool {
    reference.alternatives.len() > 1
        || reference
            .alternatives
            .iter()
            .any(|atom| matches!(atom.name.as_str(), "POINTER" | "FUNCTION"))
}

pub(crate) fn compatible(expected: &Type, actual: &Type) -> bool {
    match (expected, actual) {
        (
            Type::Function {
                parameters: expected_parameters,
                return_type: expected_return,
            },
            Type::Function {
                parameters: actual_parameters,
                return_type: actual_return,
            },
        ) => {
            expected_parameters.len() == actual_parameters.len()
                && expected_parameters
                    .iter()
                    .zip(actual_parameters)
                    .all(|(expected, actual)| compatible(expected, actual))
                && compatible(expected_return, actual_return)
        }
        (
            Type::Named(expected),
            Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. },
        )
        | (
            Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. },
            Type::Named(expected),
        ) => expected.rsplit('.').next() == Some(name.as_str()),
        (Type::Named(expected), Type::Named(actual)) => {
            expected == actual
                || (expected.starts_with("Net.") && actual == &format!("HOST.{expected}"))
                || (actual.starts_with("Net.") && expected == &format!("HOST.{actual}"))
        }
        (Type::Alternative(expected), Type::Alternative(actual)) => actual
            .iter()
            .all(|actual| expected.iter().any(|expected| compatible(expected, actual))),
        // A numeric literal takes one alternative, which it must fit
        // (0.7.md, "Numeric literals in alternative types").
        (Type::Alternative(expected), actual @ (Type::IntegerLiteral(_) | Type::FloatLiteral)) => {
            NumericClass::of_literal(actual)
                .and_then(|class| numeric_alternative(expected, class))
                .is_some_and(|alternative| compatible(alternative, actual))
        }
        (Type::Alternative(expected), actual) => {
            expected.iter().any(|expected| compatible(expected, actual))
        }
        (expected, Type::Alternative(actual)) => {
            actual.iter().all(|actual| compatible(expected, actual))
        }
        (Type::Integer(expected), Type::IntegerLiteral(value)) => {
            integer_literal_fits(value, *expected)
        }
        (Type::Float(_), Type::FloatLiteral) => true,
        (
            Type::Vector {
                element: expected,
                dimensions: expected_dimensions,
            },
            Type::Vector {
                element: actual,
                dimensions: actual_dimensions,
            },
        ) => {
            (expected_dimensions == actual_dimensions
                || open_first_dimension(expected_dimensions, actual_dimensions))
                && compatible(expected, actual)
        }
        (
            Type::Vector {
                element: expected,
                dimensions: expected_dimensions,
            },
            Type::Pointer {
                element: actual, ..
            },
        ) if open_first_dimension(expected_dimensions, &[bn_types::RUNTIME_DIMENSION])
            && compatible(expected, actual) =>
        {
            true
        }
        (
            Type::Pointer {
                element: expected,
                length: expected_length,
            },
            Type::Pointer {
                element: actual,
                length: actual_length,
            },
        ) => {
            let void_conversion = is_void(expected) || is_void(actual);
            void_conversion
                || (compatible(expected, actual)
                    && pointer_lengths_compatible(*expected_length, *actual_length))
        }
        (expected, actual) => expected == actual,
    }
}

pub(crate) fn is_void(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "VOID")
}

/// Whether `ty` is the built-in `Task` handle (or an alternative holding it).
#[must_use]
pub(crate) fn is_core_task_type(ty: &Type) -> bool {
    match ty {
        Type::Named(name) | Type::TypeName(name) => name == "Task",
        Type::Alternative(alternatives) => alternatives.iter().any(is_core_task_type),
        _ => false,
    }
}

/// Whether `ty` is the standard dispatch class `class` (`Ticket`, `Queue`): a
/// class of that name exported by a standard module. Only `AWAIT` on a
/// ticket and `ASYNC` on a queue get the dispatch rules; any other `Wait` or
/// `Async` is an ordinary method.
#[must_use]
pub(crate) fn is_dispatch_class(
    ty: &Type,
    standard_modules: &std::collections::HashSet<ModuleId>,
    class: &str,
) -> bool {
    match ty {
        Type::ImportedNamed { module, name } => name == class && standard_modules.contains(module),
        Type::Alternative(alternatives) => alternatives
            .iter()
            .any(|alternative| is_dispatch_class(alternative, standard_modules, class)),
        _ => false,
    }
}

/// The six dispatch handle classes: `Queue`, `Ticket`, `Group`, `Barrier`, `Semaphore`, `Mutex`.
/// A class imported from a standard module is matched by its module; a bare name
/// (`Type::Named`) names a class of the module being analyzed, so it is a
/// dispatch class only when that module is itself a standard module
/// declaring its own classes. A user class called `Queue` is a user class.
#[must_use]
pub(crate) fn is_dispatch_sync_class(
    ty: &Type,
    standard_modules: &std::collections::HashSet<ModuleId>,
    in_standard_module: bool,
) -> bool {
    const CLASSES: &[&str] = &["Queue", "Ticket", "Group", "Barrier", "Semaphore", "Mutex"];
    match ty {
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            CLASSES.contains(&name.as_str()) && standard_modules.contains(module)
        }
        Type::Named(name) | Type::TypeName(name) => {
            in_standard_module
                && (CLASSES.contains(&name.as_str())
                    || CLASSES.iter().any(|c| name.ends_with(&format!(".{c}"))))
        }
        _ => false,
    }
}

/// Allowed argument types for an `ASYNC` task:
/// scalar integers (`INT8` through `UINT64`), floats (`FLOAT32`, `FLOAT64`),
/// `BOOLEAN`, `STRING`, `DATE`, `TIME`, `TIMESTAMP`, and the 6 dispatch classes.
/// Objects, vectors, structs, alternatives, and other library handles are rejected.
#[must_use]
pub(crate) fn is_valid_async_parameter_type(
    ty: &Type,
    standard_modules: &std::collections::HashSet<ModuleId>,
    in_standard_module: bool,
) -> bool {
    match ty {
        Type::Boolean
        | Type::Integer(_)
        | Type::IntegerLiteral(_)
        | Type::Float(_)
        | Type::FloatLiteral
        | Type::String => true,
        Type::Named(name) | Type::TypeName(name)
            if matches!(name.as_str(), "DATE" | "TIME" | "TIMESTAMP") =>
        {
            true
        }
        _ => is_dispatch_sync_class(ty, standard_modules, in_standard_module),
    }
}

#[must_use]
pub fn display(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::TypeName(name) => name.clone(),
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            format!("MODULE#{}.{}", module.0, name)
        }
        Type::Boolean => "BOOLEAN".into(),
        Type::Integer(kind) => crate::types::integer_type_name(*kind).into(),
        Type::IntegerLiteral(value) => integer_literal_type_name(value).into(),
        Type::Float(FloatType::Float32) => "FLOAT32".into(),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => "FLOAT64".into(),
        Type::String => "STRING".into(),
        Type::Null => "NULL".into(),
        Type::NotAvailable => "NA".into(),
        Type::EndOfFile => "EOF".into(),
        Type::HostArgs => bn_catalog::text("frontend", "msg.host_args").into(),
        Type::Unknown => "UNKNOWN".into(),
        Type::HostClock => "HOST.Clock".into(),
        Type::HostRandom => "HOST.Random".into(),
        Type::HostConsole => "HOST.Console".into(),
        Type::HostKeyboard => bn_catalog::keyboard::CAPABILITY.into(),
        Type::HostFileSystem => "HOST.FileSystem".into(),
        Type::HostNet => "HOST.Net".into(),
        Type::HostExec => "HOST.Exec".into(),
        Type::HostEnv => "HOST.Env".into(),
        Type::HostConfig => bn_types::HOST_CONFIG.into(),
        Type::HostNativeHandle => bn_types::HOST_NATIVE_HANDLE.into(),
        Type::Module(id) => format!("MODULE {}", id.0),
        Type::Alternative(alternatives) => alternatives
            .iter()
            .map(|member| {
                let rendered = display(member);
                if matches!(member, Type::Function { .. }) {
                    format!("({rendered})")
                } else {
                    rendered
                }
            })
            .collect::<Vec<_>>()
            .join(" OR "),
        Type::Function {
            parameters,
            return_type,
        } => format!(
            "FUNCTION({}) AS {}",
            parameters
                .iter()
                .map(display)
                .collect::<Vec<_>>()
                .join(", "),
            display(return_type)
        ),
        Type::Vector {
            element,
            dimensions,
        } => format!(
            "{}{}",
            display(element),
            dimensions
                .iter()
                .fold(String::new(), |mut name, dimension| {
                    use std::fmt::Write;
                    if *dimension == bn_types::RUNTIME_DIMENSION {
                        name.push_str("[]");
                    } else {
                        let _ = write!(name, "[{dimension}]");
                    }
                    name
                })
        ),
        Type::Pointer { element, length } => match length {
            PointerLength::One => format!("POINTER TO {}", display(element)),
            PointerLength::Fixed(length) => {
                format!("POINTER TO {}[{length}]", display(element))
            }
            PointerLength::Dynamic => format!("POINTER TO {}[]", display(element)),
        },
    }
}

#[must_use]
pub(crate) fn typeof_name(ty: &Type) -> String {
    match ty {
        Type::Boolean => "BOOLEAN".into(),
        Type::Integer(IntegerType::Byte) => "BYTE".into(),
        Type::Integer(IntegerType::Int8) => "INT8".into(),
        Type::Integer(IntegerType::Int16) => "INT16".into(),
        Type::Integer(IntegerType::Int32) | Type::IntegerLiteral(_) => "INT32".into(),
        Type::Integer(IntegerType::Int64) => "INT64".into(),
        Type::Integer(IntegerType::UInt16) => "UINT16".into(),
        Type::Integer(IntegerType::UInt32) => "UINT32".into(),
        Type::Integer(IntegerType::UInt64) => "UINT64".into(),
        Type::Float(FloatType::Float32) => "FLOAT32".into(),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => "FLOAT64".into(),
        Type::String => "STRING".into(),
        Type::Null => "NULL".into(),
        Type::NotAvailable => "NA".into(),
        Type::EndOfFile => "EOF".into(),
        Type::Alternative(types) => types
            .iter()
            .map(typeof_name)
            .collect::<Vec<_>>()
            .join(" OR "),
        Type::Vector {
            element,
            dimensions,
        } => format!(
            "{}{}",
            typeof_name(element),
            dimensions
                .iter()
                .fold(String::new(), |mut name, dimension| {
                    use std::fmt::Write;
                    let _ = write!(name, "[{dimension}]");
                    name
                })
        ),
        other => display(other),
    }
}

/// The element of `POINTER TO T OR NULL`, the only alternative that indexes
/// before `IS` narrows it.
pub(crate) fn nullable_region_element(members: &[Type]) -> Option<&Type> {
    match members {
        [Type::Pointer { element, .. }, Type::Null]
        | [Type::Null, Type::Pointer { element, .. }]
            if !is_void(element) =>
        {
            Some(element)
        }
        _ => None,
    }
}
