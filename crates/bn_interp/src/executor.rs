#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

mod library_handle;
use self::host_calls::require_console;
pub use self::overflow::integer_from_count as integer_from_count_pub;
pub use self::overflow::{conversion_overflow, numeric_overflow};
use self::overflow::{integer_from_count, integer_from_u64};

mod arc_verifier;
mod calls;
mod class_initialization;
mod debug_view;
pub use debug_view::{KeptBindings, KeptView};
mod dispatch;
mod fields;
mod function_execution;
mod functions;
mod host_calls;
mod host_services;
mod indexing;
mod instructions;
mod library_calls;
pub(crate) use library_calls::relocate as relocate_library_diagnostic;
mod objects;
mod observation;
mod overflow;
mod ownership;
mod release_queue;
pub(crate) use release_queue::ReleaseQueue;
mod print_output;
mod values;
mod vector_shapes;
mod watch;
pub(crate) use function_execution::FunctionExecution;

fn unary(operator: UnaryOp, operand: &Value, ty: &Type, span: Span) -> Result<Value, Diagnostic> {
    match (operator, operand) {
        (UnaryOp::Minus, Value::Integer(value, _)) => {
            checked_integer(value.checked_neg(), ty, span)
        }
        (UnaryOp::Minus, Value::Float(value, _)) => Ok(float_value(-value, float_kind(ty))),
        (UnaryOp::Not, Value::Boolean(value)) => Ok(Value::Boolean(!value)),
        (UnaryOp::Not, Value::Integer(value, _)) => checked_integer(Some(!value), ty, span),
        _ => Err(super::type_mismatch(
            "numeric or BOOLEAN operand",
            "incompatible value",
            format!("unary {operator}"),
            span,
        )),
    }
}

/// The INT32 or INT64 result of `left operator right`, for operands that fit
/// 64 bits. `None` sends the caller to [`binary`], which computes in 128 bits
/// and reports overflow and division by zero.
#[inline]
fn fast_integer(
    operator: BinaryOp,
    left: i128,
    right: i128,
    kind: bn_types::IntegerType,
) -> Option<i64> {
    let (left, right) = (i64::try_from(left).ok()?, i64::try_from(right).ok()?);
    let result = match operator {
        BinaryOp::Plus => left.checked_add(right),
        BinaryOp::Minus => left.checked_sub(right),
        BinaryOp::Star => left.checked_mul(right),
        BinaryOp::Percent if left >= 0 && right > 0 => Some(left % right),
        BinaryOp::Percent => left.checked_rem_euclid(right),
        _ => None,
    }?;
    (kind == bn_types::IntegerType::Int64 || i32::try_from(result).is_ok()).then_some(result)
}

/// Joins two strings into one shared value, reporting an unreservable buffer
/// as `ALLOCATION_TOO_LARGE`.
fn concatenate_strings(left: &str, right: &str, span: Span) -> Result<Value, Diagnostic> {
    concatenate_strings_with(left, right, span, |text, total| {
        text.try_reserve_exact(total).is_ok()
    })
}

/// As [`concatenate_strings`], with the buffer reservation injectable so the
/// allocation-failure path can be exercised without exhausting host memory.
fn concatenate_strings_with(
    left: &str,
    right: &str,
    span: Span,
    reserve: impl FnOnce(&mut String, usize) -> bool,
) -> Result<Value, Diagnostic> {
    if left
        .len()
        .checked_add(right.len())
        .is_none_or(|total| total > bn_rt::string::MAX_STRING_BYTES)
    {
        return Err(runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_rt::string::string_limit_exceeded(),
            span,
        ));
    }
    let Some(joined) = bn_value::SharedString::try_concat_with(left, right, reserve) else {
        return Err(runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_rt::string::string_limit_exceeded(),
            span,
        ));
    };
    Ok(Value::String(joined))
}

#[allow(clippy::too_many_lines)] // Operator behavior is intentionally explicit and centralized.
fn binary(
    operator: BinaryOp,
    left: &Value,
    right: &Value,
    ty: &Type,
    span: Span,
    module: &bn_ir::Module,
    pointer_len: Option<u64>,
) -> Result<Value, Diagnostic> {
    if operator == BinaryOp::Is {
        let Value::Type(test) = right else {
            return Err(runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "IS requires a type operand",
                span,
            ));
        };
        return Ok(Value::Boolean(is_value_in_module(
            left,
            test,
            &module.class_model,
            &module.library_modules,
            &module.functions,
            pointer_len,
        )));
    }
    if matches!(operator, BinaryOp::Assign | BinaryOp::NotEqual) {
        let equal = equals(left, right);
        return Ok(Value::Boolean(if operator == BinaryOp::Assign {
            equal
        } else {
            !equal
        }));
    }
    if matches!(operator, BinaryOp::MemberEqual | BinaryOp::MemberNotEqual) {
        let equal = same_member(left, right);
        return Ok(Value::Boolean(equal == (operator == BinaryOp::MemberEqual)));
    }
    if let (Value::Boolean(left), Value::Boolean(right)) = (left, right) {
        return match operator {
            BinaryOp::And => Ok(Value::Boolean(*left && *right)),
            BinaryOp::Or => Ok(Value::Boolean(*left || *right)),
            BinaryOp::Xor => Ok(Value::Boolean(*left ^ *right)),
            _ => Err(super::type_mismatch(
                "AND, OR or XOR",
                operator.as_str(),
                "BOOLEAN operation",
                span,
            )),
        };
    }
    if let (Value::String(left), Value::String(right)) = (left, right) {
        // UTF-8 byte order is Unicode scalar order (0.7.md), so the bytes
        // compare without decoding; only an ordering operator asks for it.
        let order = || left.as_bytes().cmp(right.as_bytes());
        return match operator {
            BinaryOp::Plus => concatenate_strings(left, right, span),
            BinaryOp::Less => Ok(Value::Boolean(order().is_lt())),
            BinaryOp::LessEqual => Ok(Value::Boolean(order().is_le())),
            BinaryOp::Greater => Ok(Value::Boolean(order().is_gt())),
            BinaryOp::GreaterEqual => Ok(Value::Boolean(order().is_ge())),
            _ => Err(super::type_mismatch(
                bn_catalog::text("frontend", "msg.plus_or_an_ordering_operator"),
                operator.as_str(),
                "STRING operation",
                span,
            )),
        };
    }
    if operator == BinaryOp::Power && matches!(ty, Type::Float(_)) {
        let left = number_as_float(left, span)?;
        let right = number_as_float(right, span)?;
        return Ok(float_value(left.powf(right), float_kind(ty)));
    }
    if let (Value::Date(left), Value::Date(right)) = (left, right) {
        return ordered(operator, left, right, span);
    }
    if let (Value::Time(left), Value::Time(right)) = (left, right) {
        return ordered(operator, left, right, span);
    }
    if is_float_value(left) || is_float_value(right) || operator == BinaryOp::Slash {
        let left = number_as_float(left, span)?;
        let right = number_as_float(right, span)?;
        return match operator {
            BinaryOp::Plus => Ok(float_value(left + right, float_kind(ty))),
            BinaryOp::Minus => Ok(float_value(left - right, float_kind(ty))),
            BinaryOp::Star => Ok(float_value(left * right, float_kind(ty))),
            BinaryOp::Slash => Ok(float_value(left / right, float_kind(ty))),
            BinaryOp::Power => Ok(float_value(left.powf(right), float_kind(ty))),
            BinaryOp::Less => Ok(Value::Boolean(left < right)),
            BinaryOp::LessEqual => Ok(Value::Boolean(left <= right)),
            BinaryOp::Greater => Ok(Value::Boolean(left > right)),
            BinaryOp::GreaterEqual => Ok(Value::Boolean(left >= right)),
            _ => Err(super::type_mismatch(
                "numeric operator",
                operator.as_str(),
                "floating operation",
                span,
            )),
        };
    }
    let (left, _) = integer(left, span)?;
    let (right, _) = integer(right, span)?;
    match operator {
        BinaryOp::Plus => checked_integer(left.checked_add(right), ty, span),
        BinaryOp::Minus => checked_integer(left.checked_sub(right), ty, span),
        BinaryOp::Star => checked_integer(left.checked_mul(right), ty, span),
        BinaryOp::Div if right != 0 => checked_integer(left.checked_div_euclid(right), ty, span),
        BinaryOp::Percent if right != 0 => {
            checked_integer(left.checked_rem_euclid(right), ty, span)
        }
        BinaryOp::Div | BinaryOp::Percent => Err(division_by_zero(operator, span)),
        BinaryOp::Power if right >= 0 => checked_integer(
            left.checked_pow(u32::try_from(right).map_err(|_| {
                runtime_error(
                    bn_diag::DiagId::INVALID_EXPONENT,
                    bn_diag::trap_texts::EXPONENT_TOO_LARGE,
                    span,
                )
            })?),
            ty,
            span,
        ),
        BinaryOp::Power => Err(runtime_error(
            bn_diag::DiagId::INVALID_EXPONENT,
            bn_diag::trap_texts::EXPONENT_NEGATIVE,
            span,
        )),
        BinaryOp::And => checked_integer(Some(left & right), ty, span),
        BinaryOp::Or => checked_integer(Some(left | right), ty, span),
        BinaryOp::Xor => checked_integer(Some(left ^ right), ty, span),
        BinaryOp::Shl => shift(left, right, ty, true, span),
        BinaryOp::Shr => shift(left, right, ty, false, span),
        BinaryOp::Less => Ok(Value::Boolean(left < right)),
        BinaryOp::LessEqual => Ok(Value::Boolean(left <= right)),
        BinaryOp::Greater => Ok(Value::Boolean(left > right)),
        BinaryOp::GreaterEqual => Ok(Value::Boolean(left >= right)),
        _ => Err(super::type_mismatch(
            "integer operator",
            operator.as_str(),
            "integer operation",
            span,
        )),
    }
}

fn division_by_zero(operator: BinaryOp, span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::DIVISION_BY_ZERO,
        vec![(
            "operation".into(),
            bn_types::operator_spelling(operator.as_str()).into(),
        )],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("division-by-zero diagnostic schema")
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)] // shared executor helpers follow this inline module.
#[path = "executor_diagnostic_tests.rs"]
mod diagnostic_tests;

fn shift(value: i128, count: i128, ty: &Type, left: bool, span: Span) -> Result<Value, Diagnostic> {
    let width = integer_width(integer_kind(ty).unwrap_or(IntegerType::Int32));
    let Some(count) = u32::try_from(count)
        .ok()
        .filter(|count| *count < u32::from(width))
    else {
        return Err(runtime_error(
            bn_diag::DiagId::INVALID_SHIFT_COUNT,
            bn_catalog::fill("frontend", "msg.shift_count_range", &[("width", &width)]),
            span,
        ));
    };
    if left {
        checked_integer(value.checked_shl(count), ty, span)
    } else {
        let mask = (1_u128 << width) - 1;
        checked_integer(
            Some(((value.cast_unsigned() & mask) >> count).cast_signed()),
            ty,
            span,
        )
    }
}

/// `FLOAT32` keeps a finite narrowing. An infinite result is overflow.
fn finite_float(value: f64, kind: FloatType, span: Span) -> Result<Value, Diagnostic> {
    if kind == FloatType::Float32 {
        #[allow(clippy::cast_possible_truncation)]
        let narrowed = value as f32;
        if value.is_finite() && narrowed.is_infinite() {
            return Err(numeric_overflow(
                bn_diag::trap_texts::FLOAT64_TO_FLOAT32,
                span,
            ));
        }
    }
    Ok(float_value(value, kind))
}

fn cast(value: Value, ty: &Type, span: Span) -> Result<Value, Diagnostic> {
    match ty {
        Type::Boolean => Ok(Value::Boolean(match value {
            Value::Boolean(value) => value,
            Value::Integer(value, _) => value != 0,
            Value::Float(value, _) => value != 0.0,
            Value::String(value) => !value.is_empty(),
            Value::Null | Value::NotAvailable | Value::EndOfFile => false,
            _ => true,
        })),
        Type::Integer(_) => match value {
            Value::Integer(value, _) => checked_integer(Some(value), ty, span),
            #[allow(clippy::cast_possible_truncation)]
            // BN specifies truncation followed by range checking.
            Value::Float(value, _) if value.is_finite() => {
                checked_integer(Some(value.trunc() as i128), ty, span)
            }
            Value::Float(_, _) => Err(runtime_error(
                bn_diag::DiagId::INVALID_NUMERIC_CONVERSION,
                bn_diag::trap_texts::NAN_OR_INF_TO_INT,
                span,
            )),
            _ => Err(super::type_mismatch(
                "INTEGER",
                "non-integer-compatible value",
                "integer conversion",
                span,
            )),
        },
        Type::Float(_) => finite_float(number_as_float(&value, span)?, float_kind(ty), span),
        // C3: the text is exactly what PRINT writes for the value.
        Type::String => match value {
            Value::String(_) => Ok(value),
            Value::Integer(..) | Value::Float(..) | Value::Boolean(_) => {
                Ok(Value::String(shared_string(render(&value))))
            }
            _ => Err(super::type_mismatch(
                "number or BOOLEAN",
                "incompatible value",
                "text conversion",
                span,
            )),
        },
        Type::Named(_) | Type::ImportedNamed { .. } => match value {
            Value::Object { .. }
            | Value::LibraryHandle { .. }
            | Value::Record { .. }
            | Value::Handle { .. }
            | Value::Null => Ok(value),
            _ => Err(super::type_mismatch(
                "named value",
                "incompatible value",
                "named conversion",
                span,
            )),
        },
        _ if value_matches_type(&value, ty) => Ok(value),
        _ => Err(super::type_mismatch(
            "supported conversion target",
            "incompatible value or type",
            "value conversion",
            span,
        )),
    }
}

pub(super) fn coerce(value: Value, ty: &Type, span: Span) -> Result<Value, Diagnostic> {
    match (&value, ty) {
        (Value::Integer(number, _), Type::Integer(_)) => checked_integer(Some(*number), ty, span),
        (Value::Float(number, _), Type::Float(_)) => finite_float(*number, float_kind(ty), span),
        // A number stored as `INT64 OR Error` becomes that alternative's
        // width: `IS INT64` must hold (0.7.md, IS tests a declared
        // alternative), as it does in compiled code. Only a single numeric
        // alternative of the value's class is unambiguous; an exact width
        // match stays as it is.
        (_, Type::Alternative(types)) if let Some(target) = widened_alternative(&value, types) => {
            coerce(value.clone(), target, span)
        }
        (_, Type::Alternative(types)) if types.iter().any(|ty| value_matches_type(&value, ty)) => {
            Ok(value)
        }
        (val, Type::Alternative(types))
            if !matches!(val, Value::Error { .. })
                && types
                    .iter()
                    .any(|ty| matches!(ty, Type::Named(name) if name == "VOID")) =>
        {
            Ok(Value::Null)
        }
        (Value::Boolean(_), Type::Boolean)
        | (Value::String(_), Type::String)
        | (Value::Vector(_), Type::Vector { .. })
        | (Value::Function(_), Type::Function { .. })
        | (Value::Null, Type::Null)
        | (Value::NotAvailable, Type::NotAvailable)
        | (Value::EndOfFile, Type::EndOfFile)
        | (Value::HostConsole, Type::HostConsole)
        | (Value::Handle { .. }, Type::Named(_) | Type::Pointer { .. })
        | (Value::Pointer { .. }, Type::Pointer { .. })
        | (
            Value::Record { .. }
            | Value::Object { .. }
            | Value::LibraryHandle { .. }
            | Value::TcpStream(_)
            | Value::TcpListener(_)
            | Value::UdpSocket(_)
            | Value::File(_),
            Type::Named(_)
            | Type::TypeName(_)
            | Type::ImportedNamed { .. }
            | Type::ImportedTypeName { .. },
        )
        | (
            Value::Type(_),
            Type::HostClock
            | Type::HostRandom
            | Type::HostFileSystem
            | Type::HostNet
            | Type::HostExec
            | Type::HostEnv
            | Type::HostConfig
            | Type::HostKeyboard
            | Type::HostNativeHandle,
        ) => Ok(value),
        (Value::Date(_), Type::Named(name)) if name == "DATE" => Ok(value),
        (Value::Time(_), Type::Named(name)) if name == "TIME" => Ok(value),
        (Value::TimeZone(_), Type::Named(name)) if name == "TIMEZONE" => Ok(value),
        (Value::Null, Type::Named(name)) if name == "VOID" => Ok(value),
        (Value::Error { .. }, Type::Named(name)) if name == "Error" => Ok(value),
        _ => Err(super::type_mismatch(
            "IR destination type",
            "runtime value",
            "IR coercion",
            span,
        )),
    }
}

/// Gives a number passed as an argument the width of its parameter: a literal
/// has the type of its destination (0.7.md, "Numeric literals in alternative
/// types"), and the IR passes it as the value it is with no destination.
fn take_parameter_width(argument: &mut Value, ty: &Type, span: Span) -> Result<(), Diagnostic> {
    let number = matches!(argument, Value::Integer(..) | Value::Float(..));
    if number && !same_numeric_kind(argument, ty) && !matches!(ty, Type::Unknown) {
        *argument = coerce(argument.clone(), ty, span)?;
    }
    Ok(())
}

/// The numeric alternative a number must widen or narrow to: the only one of
/// its class (`INT64` in `INT64 OR Error`), when none has its exact width.
fn widened_alternative<'a>(value: &Value, types: &'a [Type]) -> Option<&'a Type> {
    if !matches!(value, Value::Integer(..) | Value::Float(..))
        || types.iter().any(|ty| same_numeric_kind(value, ty))
    {
        return None;
    }
    let mut numeric = types.iter().filter(|ty| {
        matches!(
            (value, ty),
            (Value::Integer(..), Type::Integer(_)) | (Value::Float(..), Type::Float(_))
        )
    });
    match (numeric.next(), numeric.next()) {
        (Some(target), None) => Some(target),
        _ => None,
    }
}

/// Whether `value` already has exactly the numeric type `ty` (width included).
fn same_numeric_kind(value: &Value, ty: &Type) -> bool {
    match (value, ty) {
        (Value::Integer(_, kind), Type::Integer(expected)) => kind == expected,
        (Value::Float(_, kind), Type::Float(expected)) => kind == expected,
        _ => false,
    }
}

fn checked_integer(value: Option<i128>, ty: &Type, span: Span) -> Result<Value, Diagnostic> {
    let value =
        value.ok_or_else(|| numeric_overflow(bn_diag::trap_texts::PERFORMING_INTEGER_OP, span))?;
    // Lowering folds every operation on integer constants that keeps a
    // literal type into one `Constant`, so an operation always has a sized
    // type here (0.7.md, "Integer constants without a destination").
    let kind = integer_kind(ty).unwrap_or(IntegerType::Int32);
    let (minimum, maximum) = kind.range();
    if !(minimum..=maximum).contains(&value) {
        return Err(conversion_overflow(value, kind, span));
    }
    Ok(Value::Integer(value, kind))
}

/// `$for_condition(current, end, step)`: the counted `FOR` test, read from
/// borrowed operands so the loop never copies them.
pub(crate) fn for_condition(
    current: &Value,
    end: &Value,
    step: &Value,
    span: Span,
) -> Result<Value, Diagnostic> {
    let current = integer(current, span)?.0;
    let end = integer(end, span)?.0;
    let step = integer(step, span)?.0;
    if step == 0 {
        return Err(runtime_error(
            bn_diag::DiagId::INVALID_FOR_STEP,
            bn_diag::trap_texts::FOR_STEP_ZERO,
            span,
        ));
    }
    Ok(Value::Boolean(if step > 0 {
        current <= end
    } else {
        current >= end
    }))
}

/// `$for_fits(current, step)`: `current + step` stays inside `current`'s type.
pub(crate) fn for_fits(current: &Value, step: &Value, span: Span) -> Result<Value, Diagnostic> {
    let (current, kind) = integer(current, span)?;
    let (step, _) = integer(step, span)?;
    let fits = current.checked_add(step).is_some_and(|sum| {
        let (minimum, maximum) = kind.range();
        (minimum..=maximum).contains(&sum)
    });
    Ok(Value::Boolean(fits))
}

/// The counted-`FOR` intrinsics read their operands where they are, with no
/// argument vector; `None` for any other callee.
pub(crate) fn borrowed_intrinsic(
    name: &str,
    arguments: &[ValueId],
    values: &ValueSlots,
    span: Span,
) -> Option<Result<Value, Diagnostic>> {
    let operand = |index: usize| value(values, arguments[index], span);
    match name {
        bn_ir::names::FOR_CONDITION => Some(
            operand(0).and_then(|current| for_condition(current, operand(1)?, operand(2)?, span)),
        ),
        bn_ir::names::FOR_FITS => {
            Some(operand(0).and_then(|current| for_fits(current, operand(1)?, span)))
        }
        _ => None,
    }
}

/// Language globals (`ASC`, `CHAR`, `VAL`) and the
/// `$for_condition` intrinsic. Library functions live behind the provider
/// seam (the `bn` crate's `libraries`), never here.
fn builtin(name: &str, arguments: &[Value], span: Span) -> Result<Value, Diagnostic> {
    if name == bn_ir::names::FOR_CONDITION {
        return for_condition(&arguments[0], &arguments[1], &arguments[2], span);
    }
    if name == bn_ir::names::FOR_FITS {
        return for_fits(&arguments[0], &arguments[1], span);
    }
    if name == "ASC" {
        let Value::String(text) = &arguments[0] else {
            return Err(super::type_mismatch(
                "STRING",
                "non-STRING value",
                "ASC",
                span,
            ));
        };
        return Ok(text.chars().next().map_or_else(
            || {
                Value::error_report(
                    bn_core_text::builtin::EMPTY_STRING,
                    bn_core_text::builtin::asc_operation(),
                    bn_diag::trap_texts::ASC_EMPTY_STRING.to_string(),
                    bn_core_text::builtin::failure_cause(bn_core_text::builtin::asc_operation())
                        .to_string(),
                )
            },
            |c| Value::Integer(i128::from(u32::from(c)), IntegerType::Int32),
        ));
    }
    if name == "CHAR" {
        let (code, _) = integer(&arguments[0], span)?;
        return Ok(u32::try_from(code)
            .ok()
            .and_then(char::from_u32)
            .map_or_else(
                || {
                    Value::error_report(
                        bn_core_text::builtin::INVALID_SCALAR,
                        bn_core_text::builtin::char_operation(),
                        bn_diag::trap_texts::CHAR_NOT_UNICODE.to_string(),
                        bn_core_text::builtin::failure_cause(
                            bn_core_text::builtin::char_operation(),
                        )
                        .to_string(),
                    )
                },
                |c| Value::String(shared_string(c.to_string())),
            ));
    }
    if name == "VAL" {
        let Value::String(text) = &arguments[0] else {
            return Err(super::type_mismatch(
                "STRING",
                "non-STRING value",
                name,
                span,
            ));
        };
        return Ok(Value::Float(
            bn_core_text::parse_val(text),
            FloatType::Float64,
        ));
    }
    Err(super::name_not_found(name, "builtin dispatch", span))
}
