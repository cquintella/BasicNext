// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use bn_ir::ModuleId;
use bn_types::{Type, class_model::ClassModel, test_word::TestWord};

use super::Value;

#[allow(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::match_same_arms
)]
#[must_use]
pub fn equals(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Integer(left, _), Value::Integer(right, _)) => left == right,
        (Value::Float(left, _), Value::Float(right, _)) => left == right,
        (Value::Integer(left, _), Value::Float(right, _)) => *left as f64 == *right,
        (Value::Float(left, _), Value::Integer(right, _)) => *left == *right as f64,
        (Value::Boolean(left), Value::Boolean(right)) => left == right,
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Function(left), Value::Function(right)) => left == right,
        (Value::Null, Value::Null)
        | (Value::NotAvailable, Value::NotAvailable)
        | (Value::EndOfFile, Value::EndOfFile)
        | (Value::HostConsole, Value::HostConsole) => true,
        (Value::Handle { type_name: left }, Value::Handle { type_name: right }) => left == right,
        (Value::File(left), Value::File(right)) => left == right,
        (
            Value::Error {
                code: left_code,
                message: left_message,
                ..
            },
            Value::Error {
                code: right_code,
                message: right_message,
                ..
            },
        ) => left_code == right_code && left_message == right_message,
        (Value::Object { handle: left, .. }, Value::Object { handle: right, .. }) => left == right,
        // The same handle of the same library class: identity, as an object.
        (
            Value::LibraryHandle {
                class: left_class,
                id: left,
            },
            Value::LibraryHandle {
                class: right_class,
                id: right,
            },
        ) => left == right && left_class == right_class,
        (Value::Pointer { handle: left, .. }, Value::Pointer { handle: right, .. }) => {
            left == right
        }
        (Value::Date(left), Value::Date(right)) => left == right,
        (Value::Time(left), Value::Time(right)) => left == right,
        (Value::TimeZone(left), Value::TimeZone(right)) => left == right,
        (Value::Record { record: left }, Value::Record { record: right }) => {
            left.type_name() == right.type_name()
                && left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| same_member(left, right))
        }
        (Value::Vector(left), Value::Vector(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| same_member(left, right))
        }
        _ => false,
    }
}

/// `=` of an alternative type: the two values are of the same member and equal
/// (0.7.md, "`NULL`, `NA`, `EOF`").
#[must_use]
pub fn same_member(left: &Value, right: &Value) -> bool {
    let same = match (left, right) {
        (Value::Integer(_, left), Value::Integer(_, right)) => left == right,
        (Value::Float(_, left), Value::Float(_, right)) => left == right,
        (Value::Integer(..), Value::Float(..)) | (Value::Float(..), Value::Integer(..)) => false,
        _ => true,
    };
    same && same_dimensions(left, right) && equals(left, right)
}

/// Whether two vectors that alternatives hold are of the same member, as far as
/// the IR states it. A dimension known only at run time is one of its own.
fn same_dimensions(left: &Value, right: &Value) -> bool {
    let (Value::Vector(left), Value::Vector(right)) = (left, right) else {
        return true;
    };
    let (Some(left), Some(right)) = (left.held_as(), right.held_as()) else {
        return true;
    };
    left.len() == right.len()
        && (left.iter().zip(right)).all(|(left, right)| left.fixed() == right.fixed())
}

/// Whether the member of `dimensions` is one that `test`, a vector type, names:
/// `[]` takes any dimension, and a length only the one in the type.
fn names_dimensions(test: &str, dimensions: &[bn_types::Dimension]) -> bool {
    let mut lengths = test.split('[').skip(1);
    let named = dimensions.iter().all(|dimension| {
        lengths.next().is_some_and(|length| {
            let length = length.trim_end_matches(']');
            length.is_empty()
                || dimension
                    .fixed()
                    .is_some_and(|held| length.parse() == Ok(held))
        })
    });
    named && lengths.next().is_none()
}

/// `value IS test`. An object holds a class or interface alternative when its
/// class is that type or reaches it through `classes` (a subclass, or a
/// class implementing the interface: `0.7.md`, "IS" on declared
/// alternatives).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "unit-tested entry point without module map")
)]
pub(super) fn is_value(
    value: &Value,
    test: &str,
    classes: &ClassModel,
    pointer_len: Option<u64>,
) -> bool {
    is_value_in_module(value, test, classes, &HashMap::new(), &[], pointer_len)
}

/// `value IS test`, also resolving library module prefixes so a `LibraryHandle`
/// or library BN class matches interfaces declared in its module.
pub(super) fn is_value_in_module(
    value: &Value,
    test: &str,
    classes: &ClassModel,
    library_modules: &HashMap<ModuleId, String>,
    functions: &[bn_ir::Function],
    pointer_len: Option<u64>,
) -> bool {
    if let Value::Vector(items) = value
        && test.ends_with(']')
        && items
            .held_as()
            .is_some_and(|dimensions| !names_dimensions(test, dimensions))
    {
        return false;
    }
    holds_type(
        value,
        test,
        classes,
        library_modules,
        functions,
        pointer_len,
    )
}

/// `value IS test` by the value alone, without the member that holds it.
fn holds_type(
    value: &Value,
    test: &str,
    classes: &ClassModel,
    library_modules: &HashMap<ModuleId, String>,
    functions: &[bn_ir::Function],
    pointer_len: Option<u64>,
) -> bool {
    if let Some(ty) = bn_types::scalar_test_type(test) {
        let actual = match value {
            Value::Integer(_, kind) => Type::Integer(*kind),
            Value::Float(_, kind) => Type::Float(*kind),
            Value::Boolean(_) => Type::Boolean,
            Value::String(_) => Type::String,
            _ => return false,
        };
        return actual == ty;
    }
    if let Some(word) = TestWord::of(test) {
        return match word {
            TestWord::Null => matches!(value, Value::Null),
            TestWord::NotAvailable => matches!(value, Value::NotAvailable),
            TestWord::EndOfFile => matches!(value, Value::EndOfFile),
            TestWord::NotANumber => matches!(value, Value::Float(value, _) if value.is_nan()),
            TestWord::Infinity => {
                matches!(value, Value::Float(value, _) if *value == f64::INFINITY)
            }
            TestWord::NegativeInfinity => {
                matches!(value, Value::Float(value, _) if *value == f64::NEG_INFINITY)
            }
            TestWord::Error => matches!(value, Value::Error { .. }),
            TestWord::Date => matches!(value, Value::Date(_)),
            TestWord::Time => matches!(value, Value::Time(_)),
            TestWord::TimeZone => matches!(value, Value::TimeZone(_)),
        };
    }
    match test {
        test if test.starts_with(bn_catalog::text("frontend", "msg.pointer_to_prefix")) => {
            match value {
                Value::Pointer { element, .. } => {
                    bn_types::pointers::pointer_is_holds(*element, pointer_len.unwrap_or(0), test)
                        .unwrap_or(false)
                }
                _ => false,
            }
        }
        // `ELEMENT[n][m]`: a vector of exactly `n` elements, or of any number
        // when `[n]` is `[]`, each an `ELEMENT[m]`.
        test if test.ends_with(']')
            && let Some(open) = test.find('[') =>
        {
            let close = open + test[open..].find(']').expect("closing bracket");
            let element = format!("{}{}", &test[..open], &test[close + 1..]);
            let length = &test[open + 1..close];
            matches!(value, Value::Vector(items)
            if may_hold_elements(items, &element)
                && (length.is_empty() || length.parse::<usize>() == Ok(items.len()))
                && items.iter().all(|item| {
                    holds_type(item, &element, classes, library_modules, functions, None)
                }))
        }
        _ => is_opaque_or_object_value(value, test, classes, library_modules, functions),
    }
}

/// Whether a vector with no elements may be one of `element`, a test name with
/// the dimensions below. Any other vector shows it by its elements.
fn may_hold_elements(items: &bn_value::Elements, element: &str) -> bool {
    if !items.is_empty() {
        return true;
    }
    let name = element.split_once('[').map_or(element, |(name, _)| name);
    let element = bn_types::scalar_test_type(name).unwrap_or_else(|| Type::Named(name.to_owned()));
    items
        .member()
        .map(bn_types::alternatives::element_part)
        .is_none_or(|member| Some(member) == vector_code(element))
}

/// The `member_code` of a vector of this `element`.
pub(crate) fn vector_code(element: Type) -> Option<u32> {
    bn_types::alternatives::member_code(&Type::Vector {
        element: Box::new(element),
        dimensions: Vec::new(),
    })
}

fn is_opaque_or_object_value(
    value: &Value,
    test: &str,
    classes: &ClassModel,
    library_modules: &HashMap<ModuleId, String>,
    functions: &[bn_ir::Function],
) -> bool {
    match value {
        Value::File(_) => is_host_file_type(test),
        // HOST type tests arrive under their canonical names (lowering).
        Value::TcpStream(_) => test == "HOST.Net.TCPStream",
        Value::TcpListener(_) => test == "HOST.Net.TCPListener",
        Value::UdpSocket(_) => test == "HOST.Net.UDPSocket",
        // A declared type is tested by its identity, `Name` in the program
        // and `#<module>.<Name>` elsewhere: two modules may declare the same
        // name. A library handle is an object of its class; a `Task` is of
        // the language and has no module.
        Value::LibraryHandle { class, .. } if class.provider.is_empty() => {
            class.kind.as_ref() == test
        }
        Value::LibraryHandle { class, .. } => library_modules
            .iter()
            .filter(|(_, name)| name.as_str() == class.provider.as_ref())
            .any(|(module, _)| {
                let identity =
                    format!("{}{}.{}", bn_ir::names::MODULE_PREFIX, module.0, class.kind);
                classes.is_upcast(&identity, test)
            }),
        Value::Object { class, .. } => classes.is_upcast(class, test),
        Value::Function(name) => functions
            .iter()
            .find(|function| function.name == name.as_ref())
            .is_some_and(|function| {
                let owner_module = function_owner_module(&function.name);
                let parameters: Vec<Type> = function
                    .parameters
                    .iter()
                    .map(|parameter| qualify_function_sig_type(&parameter.ty, owner_module))
                    .collect();
                let return_type = qualify_function_sig_type(&function.return_type, owner_module);
                bn_types::function_type_test_name(&parameters, &return_type) == test
            }),
        Value::Record { record } => record.type_name().as_ref() == test,
        _ => false,
    }
}

fn function_owner_module(name: &str) -> Option<bn_types::ModuleId> {
    let rest = name.strip_prefix(bn_ir::names::MODULE_PREFIX)?;
    let (digits, _) = rest.split_once('.')?;
    digits.parse::<u32>().ok().map(bn_types::ModuleId)
}

fn qualify_function_sig_type(ty: &Type, owner_module: Option<bn_types::ModuleId>) -> Type {
    let Some(module) = owner_module else {
        return ty.clone();
    };
    match ty {
        Type::Named(name)
            if !name.contains(['.', '#'])
                && !matches!(
                    name.as_str(),
                    "DATE" | "TIME" | "TIMEZONE" | "Error" | "Task" | "VOID"
                ) =>
        {
            Type::ImportedNamed {
                module,
                name: name.clone(),
            }
        }
        Type::Alternative(members) => Type::Alternative(
            members
                .iter()
                .map(|member| qualify_function_sig_type(member, owner_module))
                .collect(),
        ),
        Type::Function {
            parameters,
            return_type,
        } => Type::Function {
            parameters: parameters
                .iter()
                .map(|parameter| qualify_function_sig_type(parameter, owner_module))
                .collect(),
            return_type: Box::new(qualify_function_sig_type(return_type, owner_module)),
        },
        Type::Vector {
            element,
            dimensions,
        } => Type::Vector {
            element: Box::new(qualify_function_sig_type(element, owner_module)),
            dimensions: dimensions.clone(),
        },
        Type::Pointer { element, length } => Type::Pointer {
            element: Box::new(qualify_function_sig_type(element, owner_module)),
            length: *length,
        },
        _ => ty.clone(),
    }
}

#[allow(clippy::too_many_lines)] // One arm per value/type pair.
pub(super) fn value_matches_type(value: &Value, ty: &Type) -> bool {
    match (value, ty) {
        (Value::Integer(_, _), Type::Integer(_))
        | (Value::Float(_, _), Type::Float(_))
        | (Value::Boolean(_), Type::Boolean)
        | (Value::Function(_), Type::Function { .. })
        | (Value::String(_), Type::String)
        | (Value::Vector(_), Type::Vector { .. })
        | (Value::Null, Type::Null)
        | (Value::NotAvailable, Type::NotAvailable)
        | (Value::EndOfFile, Type::EndOfFile)
        | (
            Value::Object { .. } | Value::LibraryHandle { .. },
            Type::Named(_)
            | Type::TypeName(_)
            | Type::ImportedNamed { .. }
            | Type::ImportedTypeName { .. },
        )
        | (Value::Pointer { .. }, Type::Pointer { .. }) => true,
        (Value::Date(_), Type::Named(name)) if name == "DATE" => true,
        (Value::Time(_), Type::Named(name)) if name == "TIME" => true,
        (Value::TimeZone(_), Type::Named(name)) if name == "TIMEZONE" => true,
        (Value::Error { .. }, Type::Named(name)) => name == "Error",
        (Value::TcpStream(_), Type::Named(name)) => name == "HOST.Net.TCPStream",
        (Value::TcpListener(_), Type::Named(name)) => name == "HOST.Net.TCPListener",
        (Value::UdpSocket(_), Type::Named(name)) => name == "HOST.Net.UDPSocket",
        (Value::File(_), Type::Named(name) | Type::TypeName(name)) => is_host_file_type(name),
        (Value::Null, Type::Named(name)) => name == "VOID",
        (
            Value::Record { record },
            Type::Named(name)
            | Type::TypeName(name)
            | Type::ImportedNamed { name, .. }
            | Type::ImportedTypeName { name, .. },
        ) => {
            record.type_name().as_ref() == name
                || record.type_name().rsplit('.').next() == Some(name.as_str())
                || record.type_name().rsplit('.').next() == name.rsplit('.').next()
                || (name.starts_with("Net.")
                    && record.type_name().as_ref() == format!("HOST.{name}"))
        }
        _ => false,
    }
}

pub(super) fn is_host_file_type(name: &str) -> bool {
    name == "FS.File" || (name.ends_with(".File") && !name.starts_with('#'))
}

/// `File.<method>` for a `<alias>.File.<method>` callee on a `Value::File`.
pub(super) fn host_file_member(name: &str) -> Option<String> {
    let (_, method) = name.rsplit_once('.')?;
    is_host_file_method(name).then(|| format!("File.{method}"))
}

pub(super) fn is_host_file_method(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(owner, method)| {
        is_host_file_type(owner)
            && matches!(
                method,
                "Close"
                    | "ReadLine"
                    | "ReadAll"
                    | "Write"
                    | "ReadBytes"
                    | "WriteBytes"
                    | "WriteLine"
            )
    })
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
