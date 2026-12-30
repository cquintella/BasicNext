// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::frame_storage::ValueSlots;

use crate::temporal;
use bn_diag::Diagnostic;
use bn_ir::{BasicBlock, BlockId, Constant, Function, ValueId};
use bn_source::Span;
use bn_types::{IntegerType, Type};

use super::{
    RecordValue, Value, float_kind, float_value, integer_kind, parse_float, parse_integer,
    runtime_error, shared_string, type_mismatch,
};

pub(super) fn find_block(function: &Function, id: BlockId) -> Result<&BasicBlock, Diagnostic> {
    function
        .blocks
        .get(id.0 as usize)
        .filter(|block| block.id == id)
        .ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "basic block does not exist",
                function.span,
            )
        })
}

pub(super) fn set(values: &mut ValueSlots, destination: ValueId, value: Value) {
    values.insert(destination, value);
}

pub(super) fn value(values: &ValueSlots, id: ValueId, span: Span) -> Result<&Value, Diagnostic> {
    values.get(id).ok_or_else(|| {
        runtime_error(
            bn_diag::DiagId::INVALID_IR,
            format!("value %{} is undefined", id.0),
            span,
        )
    })
}

pub(super) fn constant_value(
    constant: &Constant,
    ty: &Type,
    span: Span,
) -> Result<Value, Diagnostic> {
    match constant {
        Constant::Integer(value) => Ok(Value::Integer(
            parse_integer(value).ok_or_else(|| {
                runtime_error(
                    bn_diag::DiagId::INVALID_IR,
                    "invalid integer constant",
                    span,
                )
            })?,
            integer_kind(ty).unwrap_or(IntegerType::Int32),
        )),
        Constant::Float(value) => Ok(float_value(parse_float(value), float_kind(ty))),
        Constant::String(value) => Ok(Value::String(shared_string(value.as_str()))),
        Constant::Boolean(value) => Ok(Value::Boolean(*value)),
        Constant::Null => Ok(Value::Null),
        Constant::NotAvailable => Ok(Value::NotAvailable),
        Constant::EndOfFile => Ok(Value::EndOfFile),
        Constant::Function(value) => Ok(Value::Function(shared_string(value.as_str()))),
        Constant::Type(value) => Ok(Value::Type(shared_string(value.as_str()))),
        Constant::HostConsole => Ok(Value::HostConsole),
        Constant::HostArgs => Ok(Value::HostArgs),
    }
}

pub(super) fn empty_named(name: &str) -> Value {
    if name == bn_catalog::text("modules", "type.host_net_endpoint") {
        let address = Value::Record {
            record: RecordValue::new(
                bn_catalog::text("modules", "type.host_net_address"),
                vec![Value::String(shared_string(bn_catalog::text(
                    "net",
                    "endpoint.default.address",
                )))],
            ),
        };
        return Value::Record {
            record: RecordValue::new(name, vec![address, Value::Integer(0, IntegerType::UInt16)]),
        };
    }
    match name {
        "DATE" => Value::Date(temporal::default_date()),
        "TIME" => Value::Time(temporal::default_time()),
        "TIMEZONE" => Value::TimeZone("UTC".into()),
        "VOID" => Value::Handle {
            type_name: name.into(),
        },
        "Error" => Value::error(0, shared_string("")),
        _ => Value::Record {
            record: RecordValue::new(name, Vec::new()),
        },
    }
}

/// # Errors
///
/// Returns `ARITY_MISMATCH` when `arguments.len() != expected`.
pub fn require_arity(
    name: &str,
    arguments: &[Value],
    expected: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    if arguments.len() == expected {
        Ok(())
    } else {
        Err(type_mismatch(
            format!("{expected} argument(s)"),
            format!("{} argument(s)", arguments.len()),
            name,
            span,
        ))
    }
}

pub(super) fn default_function_owner(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) | Type::TypeName(name) => Some(name.clone()),
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            Some(format!("#{}.{name}", module.0))
        }
        _ => None,
    }
}
