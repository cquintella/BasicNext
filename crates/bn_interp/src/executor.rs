#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

mod helpers;
mod library_handle;
pub use self::helpers::integer_from_count as integer_from_count_pub;
pub use self::helpers::numeric_overflow;
use self::helpers::{integer_from_count, integer_from_u64, lifecycle_dispatch, require_console};

mod arc_verifier;
mod debug_view;
mod ownership;
mod part1;
mod part10;
mod part11;
mod part2;
mod part3;
mod part5;
mod part7;

fn unary(operator: &str, operand: &Value, ty: &Type, span: Span) -> Result<Value, Diagnostic> {
    match (operator, operand) {
        ("Minus", Value::Integer(value, _)) => checked_integer(value.checked_neg(), ty, span),
        ("Minus", Value::Float(value, _)) => Ok(float_value(-value, float_kind(ty))),
        ("NOT", Value::Boolean(value)) => Ok(Value::Boolean(!value)),
        ("NOT", Value::Integer(value, _)) => checked_integer(Some(!value), ty, span),
        _ => Err(super::type_mismatch(
            "numeric or BOOLEAN operand",
            "incompatible value",
            format!("unary {operator}"),
            span,
        )),
    }
}

#[allow(clippy::too_many_lines)] // Operator behavior is intentionally explicit and centralized.
fn binary(
    operator: &str,
    left: &Value,
    right: &Value,
    ty: &Type,
    span: Span,
    classes: &bn_types::class_model::ClassModel,
    pointer_len: Option<u64>,
) -> Result<Value, Diagnostic> {
    if operator == "IS" {
        let Value::Type(test) = right else {
            return Err(runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "IS requires a type operand",
                span,
            ));
        };
        return Ok(Value::Boolean(is_value(left, test, classes, pointer_len)));
    }
    if matches!(operator, "Assign" | "NotEqual") {
        let equal = equals(left, right);
        return Ok(Value::Boolean(if operator == "Assign" {
            equal
        } else {
            !equal
        }));
    }
    if let (Value::Boolean(left), Value::Boolean(right)) = (left, right) {
        return match operator {
            "AND" => Ok(Value::Boolean(*left && *right)),
            "OR" => Ok(Value::Boolean(*left || *right)),
            "XOR" => Ok(Value::Boolean(*left ^ *right)),
            _ => Err(super::type_mismatch(
                "AND, OR or XOR",
                operator,
                "BOOLEAN operation",
                span,
            )),
        };
    }
    if let (Value::String(left), Value::String(right)) = (left, right) {
        // UTF-8 byte order is Unicode scalar order (0.6.md), so the bytes
        // compare without decoding; only an ordering operator asks for it.
        let order = || left.as_bytes().cmp(right.as_bytes());
        return match operator {
            "Plus" => {
                let mut joined = String::with_capacity(left.len() + right.len());
                joined.push_str(left);
                joined.push_str(right);
                Ok(Value::String(shared_string(joined)))
            }
            "Less" => Ok(Value::Boolean(order().is_lt())),
            "LessEqual" => Ok(Value::Boolean(order().is_le())),
            "Greater" => Ok(Value::Boolean(order().is_gt())),
            "GreaterEqual" => Ok(Value::Boolean(order().is_ge())),
            _ => Err(super::type_mismatch(
                bn_catalog::text("frontend", "msg.plus_or_an_ordering_operator"),
                operator,
                "STRING operation",
                span,
            )),
        };
    }
    if operator == "Power" && matches!(ty, Type::Float(_)) {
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
    if is_float_value(left) || is_float_value(right) || operator == "Slash" {
        let left = number_as_float(left, span)?;
        let right = number_as_float(right, span)?;
        return match operator {
            "Plus" => Ok(float_value(left + right, float_kind(ty))),
            "Minus" => Ok(float_value(left - right, float_kind(ty))),
            "Star" => Ok(float_value(left * right, float_kind(ty))),
            "Slash" => Ok(float_value(left / right, float_kind(ty))),
            "Power" => Ok(float_value(left.powf(right), float_kind(ty))),
            "Less" => Ok(Value::Boolean(left < right)),
            "LessEqual" => Ok(Value::Boolean(left <= right)),
            "Greater" => Ok(Value::Boolean(left > right)),
            "GreaterEqual" => Ok(Value::Boolean(left >= right)),
            _ => Err(super::type_mismatch(
                "numeric operator",
                operator,
                "floating operation",
                span,
            )),
        };
    }
    let (left, _) = integer(left, span)?;
    let (right, _) = integer(right, span)?;
    match operator {
        "Plus" => checked_integer(left.checked_add(right), ty, span),
        "Minus" => checked_integer(left.checked_sub(right), ty, span),
        "Star" => checked_integer(left.checked_mul(right), ty, span),
        "DIV" if right != 0 => checked_integer(left.checked_div_euclid(right), ty, span),
        "Percent" if right != 0 => checked_integer(left.checked_rem_euclid(right), ty, span),
        "DIV" | "Percent" => Err(division_by_zero(operator, span)),
        "Power" if right >= 0 => checked_integer(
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
        "Power" => Err(runtime_error(
            bn_diag::DiagId::INVALID_EXPONENT,
            bn_diag::trap_texts::EXPONENT_NEGATIVE,
            span,
        )),
        "AND" => checked_integer(Some(left & right), ty, span),
        "OR" => checked_integer(Some(left | right), ty, span),
        "XOR" => checked_integer(Some(left ^ right), ty, span),
        "SHL" => shift(left, right, ty, true, span),
        "SHR" => shift(left, right, ty, false, span),
        "Less" => Ok(Value::Boolean(left < right)),
        "LessEqual" => Ok(Value::Boolean(left <= right)),
        "Greater" => Ok(Value::Boolean(left > right)),
        "GreaterEqual" => Ok(Value::Boolean(left >= right)),
        _ => Err(super::type_mismatch(
            "integer operator",
            operator,
            "integer operation",
            span,
        )),
    }
}

fn division_by_zero(operator: &str, span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::DIVISION_BY_ZERO,
        vec![(
            "operation".into(),
            bn_types::operator_spelling(operator).into(),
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
mod diagnostic_tests {
    use super::{default_span, division_by_zero};

    #[test]
    fn division_by_zero_preserves_operator_fact() {
        let diagnostic = division_by_zero("Percent", default_span());
        let spec = diagnostic
            .structured
            .expect("division-by-zero must use the structured catalog");
        assert_eq!(spec.id.code(), "DIVISION_BY_ZERO");
        assert_eq!(spec.args[0].0, "operation");
        // The source spelling, not the IR operator name.
        assert_eq!(spec.args[0].1.to_string(), "%");
    }

    #[test]
    fn index_error_preserves_bound_and_context_facts() {
        let diagnostic = super::super::index_out_of_bounds(4, 3, "vector", default_span());
        let spec = diagnostic
            .structured
            .expect("index error must use the structured catalog");
        assert_eq!(spec.id.code(), "INDEX_OUT_OF_BOUNDS");
        assert_eq!(spec.args[0].1.to_string(), "4");
        assert_eq!(spec.args[1].1.to_string(), "3");
        assert_eq!(spec.args[2].1.to_string(), "vector");
    }
}

fn shift(value: i128, count: i128, ty: &Type, left: bool, span: Span) -> Result<Value, Diagnostic> {
    let width = integer_width(integer_kind(ty).unwrap_or(IntegerType::Int32));
    let Some(count) = u32::try_from(count)
        .ok()
        .filter(|count| *count < u32::from(width))
    else {
        return Err(runtime_error(
            bn_diag::DiagId::INVALID_SHIFT_COUNT,
            format!("shift count must be in 0..{width}"),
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
        // width: `IS INT64` must hold (0.6.md, IS tests a declared
        // alternative), as it does in compiled code. Only a single numeric
        // alternative of the value's class is unambiguous; an exact width
        // match stays as it is.
        // TODO (normative gap): which width a literal takes in `FLOAT32 OR
        // FLOAT64` is unspecified, and the backends differ.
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
            | Value::LogFields(_)
            | Value::LogEntry(_)
            | Value::LogLogger(_)
            | Value::Json(_)
            | Value::CryptoBytes(_)
            | Value::CryptoKey(_)
            | Value::CryptoSecret(_)
            | Value::CryptoSecretKey(_)
            | Value::CompressBytes(_)
            | Value::CompressZip(_),
            Type::Named(_)
            | Type::TypeName(_)
            | Type::ImportedNamed { .. }
            | Type::ImportedTypeName { .. },
        )
        | (
            Value::DispatchQueue(_)
            | Value::DispatchTicket(_)
            | Value::DispatchGroup(_)
            | Value::DispatchBarrier(_)
            | Value::DispatchSemaphore(_)
            | Value::DispatchMutex(_),
            Type::Named(_) | Type::ImportedNamed { .. },
        )
        | (
            Value::File(_),
            Type::Named(_)
            | Type::ImportedNamed { .. }
            | Type::TypeName(_)
            | Type::ImportedTypeName { .. },
        )
        | (
            Value::DataFrame(_),
            Type::Named(_)
            | Type::ImportedNamed { .. }
            | Type::TypeName(_)
            | Type::ImportedTypeName { .. },
        )
        | (
            Value::Type(_),
            Type::HostClock
            | Type::HostRandom
            | Type::HostFileSystem
            | Type::HostNet
            | Type::HostExec
            | Type::HostEnv,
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
    // type here (0.6.md, "Integer constants without a destination").
    let kind = integer_kind(ty).unwrap_or(IntegerType::Int32);
    let (minimum, maximum) = integer_range(kind);
    if !(minimum..=maximum).contains(&value) {
        return Err(numeric_overflow(
            format!(
                "converting {value} to {}",
                bn_types::integer_type_name(kind)
            ),
            span,
        ));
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
        let (minimum, maximum) = integer_range(kind);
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

/// Language globals (`ASC`, `CHAR`, `TOLOWER`, `TOUPPER`) and the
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
                    1,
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
                        1,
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
    if name == "TOLOWER" {
        let Value::String(text) = &arguments[0] else {
            return Err(super::type_mismatch(
                "STRING",
                "non-STRING value",
                "TOLOWER",
                span,
            ));
        };
        // Unicode case mapping (same as bn_rt_str_to_lower / Rust to_lowercase).
        return Ok(Value::String(shared_string(text.to_lowercase())));
    }
    if name == "TOUPPER" {
        let Value::String(text) = &arguments[0] else {
            return Err(super::type_mismatch(
                "STRING",
                "non-STRING value",
                "TOUPPER",
                span,
            ));
        };
        // Unicode case mapping (same as bn_rt_str_to_upper / Rust to_uppercase).
        return Ok(Value::String(shared_string(text.to_uppercase())));
    }
    Err(super::name_not_found(name, "builtin dispatch", span))
}
