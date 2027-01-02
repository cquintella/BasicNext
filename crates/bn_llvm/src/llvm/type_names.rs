// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Language types the backend recognizes by name. A leaf: it depends on
//! nothing else of the backend.

use bn_ir::Module;
use bn_types::{Dimension, IntegerType, Type};

/// Whether `ty` is the language's `Error`; a class a program calls `Error` is not.
pub(crate) fn is_error_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "Error")
}

pub(crate) fn string_na_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives.iter().any(|ty| matches!(ty, Type::String))
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn scalar_na_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Integer(_) | Type::Float(_) | Type::Boolean))
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn error_or_na(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(is_error_type)
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::NotAvailable))
}

pub(crate) fn float_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Float(_)))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn integer_eof_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives.iter().any(|ty| matches!(ty, Type::Integer(_)))
        && alternatives.iter().any(|ty| matches!(ty, Type::EndOfFile))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn is_net_address_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Address")
}

pub(crate) fn is_net_ping_reply_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.PingReply")
}

pub(crate) fn is_net_addresses_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Addresses")
}

pub(crate) fn is_net_endpoint_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "HOST.Net.Endpoint")
}

pub(crate) fn is_net_handle_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if matches!(name.as_str(), "HOST.Net.TCPStream" | "HOST.Net.TCPListener" | "HOST.Net.UDPSocket" | "HOST.Net.UDPPacket"))
}

pub(crate) fn is_net_value_type(ty: &Type) -> bool {
    is_net_address_type(ty)
        || is_net_cidr_type(ty)
        || is_net_ping_reply_type(ty)
        || is_net_addresses_type(ty)
        || is_net_endpoint_type(ty)
        || is_net_handle_type(ty)
}

pub(crate) fn net_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(is_error_type)
        && alternatives
            .iter()
            .any(|ty| is_net_value_type(ty) || matches!(ty, Type::String))
}

pub(crate) fn status_or_null(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.contains(&Type::Null)
        && alternatives.iter().any(|ty| {
            is_net_value_type(ty)
                || matches!(ty, Type::Named(name) if name == "FS.File" || name == "Task")
        })
}

pub(crate) fn void_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Named(name) if name == "VOID"))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn integer_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Integer(_)))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn boolean_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::Boolean))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn integer_union_payload(ty: &Type) -> Option<&Type> {
    let Type::Alternative(alternatives) = ty else {
        return None;
    };
    if !(integer_or_error(alternatives) || integer_eof_or_error(alternatives)) {
        return None;
    }
    alternatives
        .iter()
        .find(|alternative| matches!(alternative, Type::Integer(_)))
}

pub(crate) fn float_union_payload(ty: &Type) -> Option<&Type> {
    let Type::Alternative(alternatives) = ty else {
        return None;
    };
    if !float_or_error(alternatives) {
        return None;
    }
    alternatives
        .iter()
        .find(|alternative| matches!(alternative, Type::Float(_)))
}

pub(crate) fn string_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives.iter().any(|ty| matches!(ty, Type::String))
        && alternatives.iter().any(is_error_type)
}

pub(crate) fn dispatch_handle_name(name: &str) -> bool {
    matches!(
        name,
        "Queue" | "Ticket" | "Group" | "Barrier" | "Semaphore" | "Mutex"
    )
}

pub(crate) fn is_net_cidr_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == bn_catalog::text("net", "type.cidr"))
}

/// Whether `ty` is `VOID`.
pub(crate) fn is_void_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "VOID")
}

/// The alternatives with dedicated layouts in `llvm_type`.
pub(crate) fn imported_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Named(name) if name == "Error"))
        && alternatives.iter().any(|ty| {
            crate::layout::is_module_type(ty)
                || matches!(
                    ty,
                    Type::ImportedNamed { .. } | Type::ImportedTypeName { .. }
                )
        })
}

/// Whether `IS test` names `value_ty`, the non-`Error` side of `T OR Error`.
pub(crate) fn alternative_is(value_ty: &Type, test: &str) -> bool {
    match value_ty {
        Type::Named(name) => name == test,
        // Lowering emits the simple name for a standard module (`Logger`)
        // and `#<module>.<Name>` otherwise (`control_flow.rs`). An alias
        // (`Log.Logger`) or another qualifier (`Foo.Logger`) is not either.
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            bn_types::import_test_matches(*module, name, test)
        }
        Type::Null => test == "NULL",
        Type::NotAvailable => test == "NA",
        Type::EndOfFile => test == "EOF",
        // `ELEMENT[n]...`, the name lowering gives a vector test.
        Type::Vector {
            element,
            dimensions,
        } => test.split_once('[').is_some_and(|(name, rest)| {
            let tested = rest
                .trim_end_matches(']')
                .split("][")
                .map(|length| match length {
                    "" => Ok(Dimension::Open),
                    length => length.parse().map(Dimension::Fixed),
                })
                .collect::<Result<Vec<_>, _>>();
            // `[]` leaves the first dimension open.
            tested.is_ok_and(|tested| {
                tested.len() == dimensions.len()
                    && tested.iter().zip(dimensions).enumerate().all(
                        |(level, (tested, declared))| {
                            tested.fixed() == declared.fixed()
                                || level == 0 && *tested == Dimension::Open
                        },
                    )
            }) && alternative_is(element, name)
        }),
        Type::Pointer { .. } => bn_types::pointers::pointer_member_matches(value_ty, test),
        Type::Function {
            parameters,
            return_type,
        } => bn_types::function_type_test_name(parameters, return_type) == test,
        _ => bn_types::scalar_test_type(test).as_ref() == Some(value_ty),
    }
}

/// `FS.File.ReadLine`: the string, the `@.bn_eof` sentinel, or an `Error`.
pub(crate) fn string_eof_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 3
        && alternatives.iter().any(|ty| matches!(ty, Type::String))
        && alternatives.iter().any(|ty| matches!(ty, Type::EndOfFile))
        && alternatives.iter().any(is_error_type)
}

/// The pointer a `{ i1, ptr, i64 }` alternative stores for a value that is
/// neither the payload nor an `Error`: `NA` or `EOF`.
#[derive(Clone, Copy)]
pub(crate) enum Sentinel {
    NotAvailable,
    EndOfFile,
}

impl Sentinel {
    pub(crate) fn of(alternatives: &[Type]) -> Option<Self> {
        if string_na_or_error(alternatives)
            || scalar_na_or_error(alternatives)
            || error_or_na(alternatives)
        {
            Some(Self::NotAvailable)
        } else if string_eof_or_error(alternatives) || integer_eof_or_error(alternatives) {
            Some(Self::EndOfFile)
        } else {
            None
        }
    }
}

pub(crate) fn is_unsigned(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(
            IntegerType::Byte | IntegerType::UInt16 | IntegerType::UInt32 | IntegerType::UInt64
        )
    )
}

pub(crate) const HOST_PREFIX: &str = "HOST.";

fn is_provider_handle(module: &Module, id: bn_ir::ModuleId, name: &str) -> bool {
    module
        .library_bindings
        .get(&id)
        .is_some_and(|table| table.handle(name).is_some())
}

/// Qualified class name (`#<module>.<Name>`) when `ty` is a `HOST.NativeHandle`
/// library handle (or `Handle OR NULL` sentinel) represented as a 16-byte
/// `[cls_ptr, core_id]` box on the native target. Returns `None` for status
/// unions (`Handle OR Error`, which keep `i64` in field 2), `Task`, and built-in
/// `HOST.*` handles.
pub(crate) fn boxed_library_handle_class(module: &Module, ty: &Type) -> Option<String> {
    match ty {
        Type::ImportedNamed {
            module: mod_id,
            name,
        }
        | Type::ImportedTypeName {
            module: mod_id,
            name,
        } => is_provider_handle(module, (*mod_id).into(), name)
            .then(|| format!("#{}.{name}", mod_id.0)),
        // A name without a module is a type of the program, even when an
        // imported library declares a handle of the same name.
        Type::Named(name) | Type::TypeName(name) => {
            let (id, base) = bn_ir::ownership::parse_qualified_module_name(name)?;
            is_provider_handle(module, id, base).then(|| name.clone())
        }
        Type::Alternative(members) if members.len() == 2 && members.contains(&Type::Null) => {
            members
                .iter()
                .filter(|member| !matches!(member, Type::Null))
                .find_map(|member| boxed_library_handle_class(module, member))
        }
        _ => None,
    }
}

/// Whether `ty` is an `INTERFACE` (or `INTERFACE OR NULL`) declared in `module`.
pub(crate) fn is_interface_type(module: &Module, ty: &Type) -> bool {
    match ty {
        Type::Named(name) => module.interfaces.contains(name),
        Type::ImportedNamed { module: id, name } => {
            module.interfaces.contains(&format!("#{}.{name}", id.0))
        }
        Type::Alternative(members) if members.len() == 2 && members.contains(&Type::Null) => {
            members
                .iter()
                .any(|member| is_interface_type(module, member))
        }
        _ => false,
    }
}

pub(crate) fn is_integer_handle_type(module: &Module, ty: &Type) -> bool {
    match ty {
        Type::Named(name) | Type::TypeName(name) => {
            if let Some((id, base)) = bn_ir::ownership::parse_qualified_module_name(name) {
                return is_provider_handle(module, id, base);
            }
            if name == "FS.File" || name == "Task" {
                return true;
            }
            if let Some(rest) = name.strip_prefix(HOST_PREFIX) {
                return matches!(
                    rest,
                    "Net.TCPStream"
                        | "Net.TCPListener"
                        | "Net.UDPSocket"
                        | "Net.UDPPacket"
                        | "Exec.Result"
                );
            }
            false
        }
        Type::ImportedNamed {
            module: mod_id,
            name,
        }
        | Type::ImportedTypeName {
            module: mod_id,
            name,
        } => is_provider_handle(module, (*mod_id).into(), name),
        Type::Alternative(members) => members.iter().any(|m| is_integer_handle_type(module, m)),
        _ => false,
    }
}

pub(crate) fn region_element_label(element: &Type) -> String {
    match element {
        Type::Integer(kind) => format!("{kind:?}"),
        Type::Float(kind) => format!("{kind:?}"),
        Type::String => crate::region_runtime::STRING_REGION.into(),
        _ => "POINTER".into(),
    }
}
