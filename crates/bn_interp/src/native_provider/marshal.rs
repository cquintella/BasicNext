// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use bn_abi::thunk::{Argument, Failure, FieldKind, ResultShape, Word};
use bn_diag::Diagnostic;
use bn_rt::string::{bn_rt_str_release, c_string_from_bytes, string_text};
use bn_source::Span;
use bn_types::{FloatType, IntegerType};
use bn_value::{Value, shared_string};

use super::{EntryTarget, FieldLookup, Member};

/// The declared result types that cross as `int32_t` and are not integers.
const DATE_TYPE: &str = "DATE";
const TIME_TYPE: &str = "TIME";

pub(super) fn library_call() -> &'static str {
    bn_catalog::text("modules", "op.library_call")
}

pub(super) struct Marshalled {
    pub(super) arguments: Vec<Argument>,
    records: Vec<Vec<u64>>,
    vectors: Vec<crate::native_vector::Packed>,
    /// Writable regions: indices of their buffers in `vectors`, in parameter order.
    regions: Vec<usize>,
    held: Vec<*mut std::ffi::c_char>,
}

impl Marshalled {
    /// What the library left in each writable region, in parameter order.
    pub(super) fn written_regions(&self) -> Vec<Vec<Value>> {
        self.regions
            .iter()
            .filter_map(|index| {
                self.vectors
                    .get(*index)
                    .map(crate::native_vector::Packed::values)
            })
            .collect()
    }
}

impl Drop for Marshalled {
    fn drop(&mut self) {
        for pointer in &self.held {
            let _ = bn_rt_str_release(*pointer);
        }
    }
}

pub(super) fn marshal_with_pins(
    entry: &EntryTarget,
    arguments: &[Value],
    fields: FieldLookup,
    pinned_args: &[(usize, bn_abi::thunk::VectorArgument)],
    callback_host: Option<&super::CallbackHost<'_>>,
    span: Span,
) -> Result<Marshalled, Diagnostic> {
    if arguments.len() != entry.parameters().len() {
        return Err(crate::type_mismatch(
            entry.parameters().len(),
            arguments.len(),
            entry.symbol(),
            span,
        ));
    }
    let mut marshalled = Marshalled {
        arguments: Vec::new(),
        records: Vec::new(),
        vectors: Vec::new(),
        regions: Vec::new(),
        held: Vec::new(),
    };
    for (index, (word, value)) in entry.parameters().iter().zip(arguments.iter()).enumerate() {
        if let Some(layout) = entry.spread(index) {
            spread_struct(layout, value, &mut marshalled, span)?;
            continue;
        }
        let argument = if let Some((_, pinned)) = pinned_args.iter().find(|(i, _)| *i == index) {
            Argument::Region(*pinned)
        } else {
            one_argument(word, value, fields, callback_host, &mut marshalled, span)?
        };
        marshalled.arguments.push(argument);
    }
    Ok(marshalled)
}

fn one_argument(
    word: &Word,
    value: &Value,
    fields: FieldLookup,
    callback_host: Option<&super::CallbackHost<'_>>,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    match word {
        Word::Int32 => int32_argument(value, span),
        Word::Int64 => int_argument(value, span),
        Word::Float64 => float_argument(value, span),
        Word::Boolean => boolean_argument(value, span),
        Word::Vector(element) => vector_argument(element, value, marshalled, span),
        Word::Region(element) => region_argument(element, value, marshalled, span),
        Word::String => string_argument(value, marshalled, span),
        Word::Endpoint => endpoint_argument(value, marshalled, span),
        Word::Cidr => cidr_argument(value, marshalled, span),
        Word::Address => address_argument(value, marshalled, span),
        Word::Handle => handle_argument(value, span),
        Word::Struct(name) => struct_argument(name, value, fields, marshalled, span),
        Word::Callback => callback_argument(value, callback_host, span),
    }
}

fn malformed_record(expected: &'static str, span: Span) -> Diagnostic {
    crate::type_mismatch(
        expected,
        bn_catalog::text("modules", "msg.malformed_record"),
        library_call(),
        span,
    )
}

fn int32_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    // `DATE` and `TIME` cross as `int32_t`, as a compiled program passes them.
    let number = match value {
        Value::Date(days) => return Ok(Argument::Int32(*days)),
        Value::Time(time) => i128::from(*time),
        Value::Integer(number, _) => *number,
        _ => {
            return Err(crate::type_mismatch(
                "INT32",
                "non-integer",
                library_call(),
                span,
            ));
        }
    };
    let Ok(narrow) = i32::try_from(number) else {
        return Err(crate::runtime_error(
            bn_diag::DiagId::NUMERIC_OVERFLOW,
            library_call(),
            span,
        ));
    };
    Ok(Argument::Int32(narrow))
}

fn float_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Float(number, _) = value else {
        return Err(crate::type_mismatch(
            "FLOAT",
            "non-float",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Float64(*number))
}

fn boolean_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Boolean(flag) = value else {
        return Err(crate::type_mismatch(
            "BOOLEAN",
            "non-boolean",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Boolean(i32::from(*flag)))
}

fn vector_argument(
    element: &str,
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Some(layout) = crate::native_vector::Layout::of(element) else {
        return Err(crate::type_mismatch(
            element,
            bn_catalog::text("modules", "msg.vector_element"),
            library_call(),
            span,
        ));
    };
    let Value::Vector(items) = value else {
        return Err(crate::type_mismatch(
            element,
            "non-vector",
            library_call(),
            span,
        ));
    };
    // The elements' own type, as `bnc` passes the argument's element code;
    // an empty vector has none and crosses as declared.
    let layout = items
        .first()
        .and_then(crate::native_vector::Layout::of_value)
        .unwrap_or(layout);
    let packed = layout.pack(items, &mut marshalled.held, span)?;
    let argument = packed.argument(layout, span)?;
    marshalled.vectors.push(packed);
    Ok(Argument::Vector(argument))
}

/// A writable region arrives as the vector of its current elements
/// ([`crate::native_vector::read_regions`]); its buffer is read back after the call.
fn region_argument(
    element: &str,
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    if matches!(
        crate::native_vector::Layout::of(element),
        Some(crate::native_vector::Layout::String)
    ) {
        return Err(crate::type_mismatch(
            element,
            "region",
            library_call(),
            span,
        ));
    }
    let Argument::Vector(argument) = vector_argument(element, value, marshalled, span)? else {
        return Err(crate::type_mismatch(
            element,
            "region",
            library_call(),
            span,
        ));
    };
    marshalled
        .regions
        .push(marshalled.vectors.len().saturating_sub(1));
    Ok(Argument::Region(argument))
}

/// An `int64_t` argument. A `UINT64` crosses as its bits, as a compiled
/// program passes it and as [`integer_result`] reads it back. Only a `UINT64`
/// parameter accepts a value above the `INT64` maximum, and a literal keeps
/// its own kind, so the value alone decides.
pub(super) fn int_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Integer(number, _) = value else {
        return Err(crate::type_mismatch(
            "INT64",
            "non-integer",
            library_call(),
            span,
        ));
    };
    let narrow = i64::try_from(*number).or_else(|_| u64::try_from(*number).map(u64::cast_signed));
    let Ok(narrow) = narrow else {
        return Err(crate::runtime_error(
            bn_diag::DiagId::NUMERIC_OVERFLOW,
            library_call(),
            span,
        ));
    };
    Ok(Argument::Int64(narrow))
}

fn alloc_c_string(
    text: &str,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<*const std::ffi::c_char, Diagnostic> {
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_rt::string::string_size_fits_address_space(),
            span,
        ));
    }
    marshalled.held.push(pointer);
    Ok(pointer.cast_const())
}

fn endpoint_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "ENDPOINT",
            "non-record",
            library_call(),
            span,
        ));
    };
    let address_text = match record.get(0) {
        Some(Value::String(address)) => address.as_ref(),
        Some(Value::Record {
            record: address_record,
        }) => {
            let Some(Value::String(address)) = address_record.get(0) else {
                return Err(crate::type_mismatch(
                    "ENDPOINT",
                    bn_catalog::text("modules", "msg.malformed_address_record"),
                    library_call(),
                    span,
                ));
            };
            address.as_ref()
        }
        _ => return Err(malformed_record("ENDPOINT", span)),
    };
    let Some(Value::Integer(port, _)) = record.get(1) else {
        return Err(malformed_record("ENDPOINT", span));
    };
    let port = i32::try_from(*port).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    let address = alloc_c_string(address_text, marshalled, span)?;
    Ok(Argument::Endpoint(bn_abi::thunk::EndpointArgument {
        address,
        port,
    }))
}

fn cidr_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "CIDR",
            "non-record",
            library_call(),
            span,
        ));
    };
    let (Some(Value::String(net)), Some(Value::Integer(prefix, _))) =
        (record.get(0), record.get(1))
    else {
        return Err(malformed_record("CIDR", span));
    };
    let prefix = i32::try_from(*prefix).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    let net = alloc_c_string(net.as_ref(), marshalled, span)?;
    Ok(Argument::Cidr(bn_abi::thunk::CidrArgument { net, prefix }))
}

fn address_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "ADDRESS",
            "non-record",
            library_call(),
            span,
        ));
    };
    let Some(Value::String(text)) = record.get(0) else {
        return Err(malformed_record("ADDRESS", span));
    };
    let pointer = alloc_c_string(text.as_ref(), marshalled, span)?;
    Ok(Argument::Address(pointer))
}

fn callback_argument(
    value: &Value,
    callback_host: Option<&super::CallbackHost<'_>>,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Function(name) = value else {
        return Err(crate::type_mismatch(
            "FUNCTION",
            "non-function",
            library_call(),
            span,
        ));
    };
    let Some((module, host, sink)) = callback_host else {
        return Err(crate::type_mismatch(
            "FUNCTION",
            "callback",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Callback(crate::library_call::build_callback(
        (*module).clone(),
        name.to_string(),
        host.fork_for_task(),
        Some(sink.clone()),
    )))
}

fn string_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    if matches!(value, Value::Null) {
        return Ok(Argument::String(std::ptr::null()));
    }
    let Value::String(text) = value else {
        return Err(crate::type_mismatch(
            "STRING",
            "non-string",
            library_call(),
            span,
        ));
    };
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_rt::string::string_size_fits_address_space(),
            span,
        ));
    }
    marshalled.held.push(pointer);
    Ok(Argument::String(pointer))
}

pub(super) fn handle_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    // A program's `FS.File` is a handle of the runtime's file table, the
    // one a compiled program passes (BDFL decision, 2026-11-19).
    if let Value::File(id) = value {
        return Ok(Argument::Handle(*id));
    }
    let Value::LibraryHandle { id, .. } = value else {
        return Err(crate::type_mismatch(
            bn_catalog::text("modules", "type.handle"),
            bn_catalog::text("modules", "type.non_handle"),
            library_call(),
            span,
        ));
    };
    Ok(Argument::Handle(*id))
}

fn struct_argument(
    name: &str,
    value: &Value,
    fields: FieldLookup,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            name,
            "non-struct",
            library_call(),
            span,
        ));
    };
    let Some(layout) = fields(name) else {
        return Err(crate::type_mismatch(
            name,
            bn_catalog::text("modules", "msg.unknown_struct"),
            library_call(),
            span,
        ));
    };
    if record.len() != layout.len() || !struct_slots_fit() {
        return Err(crate::type_mismatch(
            layout.len(),
            record.len(),
            library_call(),
            span,
        ));
    }
    let mut words = Vec::with_capacity(layout.len());
    for (kind, field) in layout.iter().zip(record.iter()) {
        words.push(struct_word(*kind, field, marshalled, span)?);
    }
    marshalled.records.push(words);
    let Some(stored) = marshalled.records.last() else {
        return Err(crate::type_mismatch(name, "struct", library_call(), span));
    };
    Ok(Argument::Struct(stored.as_ptr().cast::<()>()))
}

/// Pushes the fields of the `STRUCT` `value` as separate arguments, in
/// declaration order: how a shared-object member, which has no thunk to read
/// a record, receives it (a compiled program passes the same arguments).
fn spread_struct(
    layout: &[FieldKind],
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<(), Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "STRUCT",
            "non-struct",
            library_call(),
            span,
        ));
    };
    if record.len() != layout.len() {
        return Err(crate::type_mismatch(
            layout.len(),
            record.len(),
            library_call(),
            span,
        ));
    }
    for (kind, field) in layout.iter().zip(record.iter()) {
        let argument = match kind {
            FieldKind::String => string_argument(field, marshalled, span)?,
            FieldKind::Int64 => int_argument(field, span)?,
        };
        marshalled.arguments.push(argument);
    }
    Ok(())
}

fn struct_slots_fit() -> bool {
    size_of::<*const std::ffi::c_char>() == size_of::<u64>()
        && align_of::<*const std::ffi::c_char>() <= align_of::<u64>()
        && size_of::<i64>() == size_of::<u64>()
}

fn struct_word(
    kind: FieldKind,
    field: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<u64, Diagnostic> {
    match kind {
        FieldKind::String => string_word(field, marshalled, span),
        FieldKind::Int64 => int_word(field, span),
    }
}

fn string_word(field: &Value, marshalled: &mut Marshalled, span: Span) -> Result<u64, Diagnostic> {
    let Value::String(text) = field else {
        return Err(crate::type_mismatch(
            "STRING",
            "non-string",
            library_call(),
            span,
        ));
    };
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_rt::string::string_size_fits_address_space(),
            span,
        ));
    }
    marshalled.held.push(pointer);
    u64::try_from(pointer as usize)
        .map_err(|_| crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span))
}

fn int_word(field: &Value, span: Span) -> Result<u64, Diagnostic> {
    let Value::Integer(number, _) = field else {
        return Err(crate::type_mismatch(
            "INT64",
            "non-integer",
            library_call(),
            span,
        ));
    };
    let narrow = i64::try_from(*number).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    Ok(u64::from_ne_bytes(narrow.to_ne_bytes()))
}

/// Why a call of a native member gives no value.
pub(super) enum CallFailure {
    /// A diagnostic of the call itself, an argument or a result out of range.
    Raised(Diagnostic),
    /// The member stopped: the id its report names, empty when it names none.
    Stopped(String),
}

impl From<Diagnostic> for CallFailure {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Raised(diagnostic)
    }
}

pub(super) fn finish(
    outcome: Result<bn_abi::thunk::Value, Failure>,
    report: &crate::library_call::ReportTexts,
    library: &str,
    member: &Member,
    span: Span,
) -> Result<Value, CallFailure> {
    Ok(match outcome {
        Ok(bn_abi::thunk::Value::None) => Value::Null,
        Ok(bn_abi::thunk::Value::Handle(0)) => return Err(CallFailure::stop(report)),
        Ok(bn_abi::thunk::Value::NotAvailable) => Value::NotAvailable,
        Ok(bn_abi::thunk::Value::Boolean(flag)) => Value::Boolean(flag),
        Ok(bn_abi::thunk::Value::Int64(number)) => integer_result(number, &member.entry, span)?,
        Ok(bn_abi::thunk::Value::Float64(number)) => float_result(number, &member.entry),
        Ok(bn_abi::thunk::Value::String(pointer)) => {
            let text = string_text(pointer).unwrap_or_default();
            let _ = bn_rt_str_release(pointer);
            Value::String(shared_string(text))
        }
        Ok(bn_abi::thunk::Value::Address(pointer)) => {
            let text = string_text(pointer).unwrap_or_default();
            let _ = bn_rt_str_release(pointer);
            Value::Record {
                record: bn_value::RecordValue::new(
                    shared_string(bn_catalog::text("modules", "type.host_net_address")),
                    vec![Value::String(shared_string(text))],
                ),
            }
        }
        Ok(bn_abi::thunk::Value::Handle(id)) => {
            let (provider, kind) = handle_class(library, member);
            Value::library_handle(shared_string(provider), shared_string(kind), id)
        }
        Ok(bn_abi::thunk::Value::CallbackResult { kind, bits, ptr }) => {
            crate::library_call::unpack_callback_result(kind, bits, ptr)
        }
        Err(_) if member.failure_stops => return Err(CallFailure::stop(report)),
        Err(_) => error_value(library, report),
    })
}

impl CallFailure {
    fn stop(report: &crate::library_call::ReportTexts) -> Self {
        Self::Stopped(if report.code == bn_abi::BN_STOP {
            report.message.clone()
        } else {
            String::new()
        })
    }

    /// The diagnostic of a failed call of `member`; `called` is the library
    /// member the program called to get there, if not `member` itself.
    pub(super) fn diagnose(self, member: &Member, called: Option<&str>, span: Span) -> Diagnostic {
        match self {
            Self::Raised(diagnostic) => diagnostic,
            Self::Stopped(reported) => stop(&reported, member, called, span),
        }
    }
}

/// The diagnostic a `stop` member raises at the call: the declared run-time
/// error its report names, or `LIBRARY_CONTRACT_BROKEN` when the report names
/// none or an id the record does not declare.
fn stop(reported: &str, member: &Member, called: Option<&str>, span: Span) -> Diagnostic {
    let declared = member
        .stops
        .iter()
        .copied()
        .find(|id| id.code() == reported);
    let (id, facts) = if let Some(id) = declared {
        (
            id,
            bn_diag::library_stop::facts(id, called.unwrap_or(&member.name)).unwrap_or_default(),
        )
    } else {
        let detail = if reported.is_empty() {
            bn_diag::library_stop::unnamed(&member.name)
        } else {
            bn_diag::library_stop::undeclared(&member.name, reported)
        };
        let detail = match called {
            Some(called) => bn_diag::library_stop::reached_from(called, &detail),
            None => detail,
        };
        (
            bn_diag::DiagId::LIBRARY_CONTRACT_BROKEN,
            vec![("detail", detail)],
        )
    };
    let args = facts
        .into_iter()
        .map(|(name, value)| (name.to_owned(), bn_diag::DiagnosticValue::Text(value)))
        .collect();
    let label = bn_diag::Label {
        span,
        style: bn_diag::LabelStyle::Primary,
        text: None,
    };
    Diagnostic::structured(id, args, vec![label]).unwrap_or_else(|text| Diagnostic {
        code: id.code(),
        message: text.into(),
        span,
        structured: None,
    })
}

/// The library and class of a handle result: the declared result type
/// (`OtherLib.Box` names another library's class), or for a constructor
/// the member's own class.
fn handle_class<'a>(library: &'a str, member: &'a Member) -> (&'a str, &'a str) {
    let declared = member.entry.declared();
    if declared.is_empty() {
        return (library, member.handle_class.as_str());
    }
    declared.split_once('.').unwrap_or((library, declared))
}

/// The integer type the module declares for the result; an `int32_t` result
/// without a declaration is `INT32`, any other `INT64`.
fn integer_kind(entry: &EntryTarget) -> IntegerType {
    match bn_types::scalar_test_type(entry.declared()) {
        Some(bn_types::Type::Integer(kind)) => kind,
        _ if entry.result() == ResultShape::Int32 => IntegerType::Int32,
        _ => IntegerType::Int64,
    }
}

/// A `UINT64` result crosses as the bits of an `int64_t`; any other kind is
/// the value itself, refused when it does not fit the declared type.
fn integer_result(number: i64, entry: &EntryTarget, span: Span) -> Result<Value, Diagnostic> {
    let overflow = || crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span);
    // `DATE` and `TIME` cross as `int32_t`, as a compiled program reads them.
    match entry.declared() {
        DATE_TYPE => {
            return i32::try_from(number)
                .map(Value::Date)
                .map_err(|_| overflow());
        }
        TIME_TYPE => {
            return u32::try_from(number)
                .map(Value::Time)
                .map_err(|_| overflow());
        }
        _ => {}
    }
    let kind = integer_kind(entry);
    let value = if kind == IntegerType::UInt64 {
        i128::from(u64::from_ne_bytes(number.to_ne_bytes()))
    } else {
        i128::from(number)
    };
    let (low, high) = kind.range();
    if value < low || value > high {
        return Err(crate::conversion_overflow(value, kind, span));
    }
    Ok(Value::Integer(value, kind))
}

/// A `double` result keeps the floating type the module declares.
fn float_result(number: f64, entry: &EntryTarget) -> Value {
    match bn_types::scalar_test_type(entry.declared()) {
        Some(bn_types::Type::Float(kind)) => Value::Float(number, kind),
        _ => Value::Float(number, FloatType::Float64),
    }
}

/// The `Error` of a failed library call: the domain of an `Error` it forwards,
/// else its own (`library`), its report's texts, and the code
/// [`bn_abi::error_code`] gives, never the status the member returned.
pub(crate) fn error_value(library: &str, report: &crate::library_call::ReportTexts) -> Value {
    Value::domain_error(
        if report.domain.is_empty() {
            library
        } else {
            report.domain.as_str()
        },
        bn_abi::error_code(report.code),
        report.operation.as_str(),
        report.message.as_str(),
        report.cause.as_str(),
    )
}

#[cfg(test)]
#[path = "marshal_tests.rs"]
mod tests;
