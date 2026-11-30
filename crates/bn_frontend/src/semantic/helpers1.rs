#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;
use bn_types::literals::{NumericClass, numeric_alternative};

pub(crate) fn allocation_length(arguments: &[Expression]) -> PointerLength {
    arguments.first().map_or(PointerLength::One, |length| {
        let ExpressionKind::Literal(Literal::Integer(length)) = &length.kind else {
            return PointerLength::Dynamic;
        };
        parse_integer(length)
            .and_then(|length| u64::try_from(length).ok())
            .map_or(PointerLength::Dynamic, PointerLength::Fixed)
    })
}
pub(crate) fn literal_type(literal: &Literal) -> Type {
    match literal {
        Literal::Integer(value) => Type::IntegerLiteral(value.clone()),
        Literal::Float(_) | Literal::Special(_) => Type::FloatLiteral,
        Literal::String(_) => Type::String,
        Literal::TypeName(_) => Type::Unknown,
        Literal::Boolean(_) => Type::Boolean,
        Literal::Null => Type::Null,
        Literal::NotAvailable => Type::NotAvailable,
        Literal::EndOfFile => Type::EndOfFile,
    }
}
pub(crate) fn is_test_type(expression: &Expression) -> Option<Type> {
    match &expression.kind {
        ExpressionKind::TypeTest { type_ref } => Some(type_from_reference(type_ref)),
        ExpressionKind::Literal(Literal::Null) => Some(Type::Null),
        ExpressionKind::Literal(Literal::NotAvailable) => Some(Type::NotAvailable),
        ExpressionKind::Literal(Literal::EndOfFile) => Some(Type::EndOfFile),
        ExpressionKind::Literal(Literal::Special(_)) => Some(Type::FloatLiteral),
        ExpressionKind::Unary { operator, operand } if operator == "Minus" => is_test_type(operand),
        ExpressionKind::Literal(Literal::TypeName(name)) | ExpressionKind::Name { name } => {
            Some(type_from_name(name))
        }
        _ => None,
    }
}
pub(crate) fn type_from_name(name: &str) -> Type {
    match name {
        "BOOLEAN" => Type::Boolean,
        "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16" | "UINT32" | "UINT64"
        | "INTEGER" | "TIMESTAMP" => Type::Integer(integer_type(name).expect("numeric type")),
        "FLOAT32" | "FLOAT64" | "FLOAT" => Type::Float(float_type(name).expect("float type")),
        "STRING" => Type::String,
        name => Type::Named(name.into()),
    }
}
pub(crate) fn integer_type(name: &str) -> Option<IntegerType> {
    match name {
        "BYTE" => Some(IntegerType::Byte),
        "INT8" => Some(IntegerType::Int8),
        "INT16" => Some(IntegerType::Int16),
        "INT32" | "INTEGER" => Some(IntegerType::Int32),
        "INT64" | "TIMESTAMP" => Some(IntegerType::Int64),
        "UINT16" => Some(IntegerType::UInt16),
        "UINT32" => Some(IntegerType::UInt32),
        "UINT64" => Some(IntegerType::UInt64),
        _ => None,
    }
}
pub(crate) fn float_type(name: &str) -> Option<FloatType> {
    match name {
        "FLOAT32" => Some(FloatType::Float32),
        "FLOAT64" | "FLOAT" => Some(FloatType::Float64),
        _ => None,
    }
}

pub(crate) fn integer_literal_fits(value: &str, target: IntegerType) -> bool {
    let parsed = parse_integer(value);
    let Some(value) = parsed else { return false };
    let (minimum, maximum) = integer_range(target);
    (minimum..=maximum).contains(&value)
}

pub(crate) fn integer_range(target: IntegerType) -> (i128, i128) {
    match target {
        IntegerType::Byte => (0, 255),
        IntegerType::Int8 => (-128, 127),
        IntegerType::Int16 => (-32_768, 32_767),
        IntegerType::Int32 => (-2_147_483_648, 2_147_483_647),
        IntegerType::Int64 => (i128::from(i64::MIN), i128::from(i64::MAX)),
        IntegerType::UInt16 => (0, 65_535),
        IntegerType::UInt32 => (0, 4_294_967_295),
        IntegerType::UInt64 => (0, i128::from(u64::MAX)),
    }
}

pub(crate) fn parse_integer(value: &str) -> Option<i128> {
    let (negative, value) = if let Some(rest) = value.strip_prefix('-') {
        (true, rest)
    } else {
        (false, value)
    };
    let parsed = if let Some(value) = value.strip_prefix("0b") {
        i128::from_str_radix(value, 2).ok()
    } else if let Some(value) = value.strip_prefix("0x") {
        i128::from_str_radix(value, 16).ok()
    } else {
        value.parse().ok()
    }?;
    Some(if negative { -parsed } else { parsed })
}

pub(crate) fn integer_literal_type_name(value: &str) -> &'static str {
    if let Some(parsed) = parse_integer(value) {
        if i128::from(i32::MIN) <= parsed && parsed <= i128::from(i32::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::Int32)
        } else if i128::from(i64::MIN) <= parsed && parsed <= i128::from(i64::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::Int64)
        } else if parsed <= i128::from(u64::MAX) {
            crate::types::integer_type_name(crate::types::IntegerType::UInt64)
        } else {
            crate::types::integer_type_name(crate::types::IntegerType::Int64)
        }
    } else {
        crate::types::integer_type_name(crate::types::IntegerType::Int32)
    }
}

pub(crate) fn constant_integer_from_type(ty: &Type) -> Option<i128> {
    let Type::IntegerLiteral(value) = ty else {
        return None;
    };
    parse_integer(value)
}

pub(crate) fn constant_integer(expression: &Expression) -> Option<i128> {
    crate::stack::guarded(|| constant_integer_unguarded(expression))
}

fn constant_integer_unguarded(expression: &Expression) -> Option<i128> {
    match &expression.kind {
        ExpressionKind::Literal(Literal::Integer(value)) => parse_integer(value),
        ExpressionKind::Unary { operator, operand } if operator == "Minus" => {
            constant_integer(operand)?.checked_neg()
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => fold_integer(operator, constant_integer(left)?, constant_integer(right)?),
        _ => None,
    }
}

/// The value of `left operator right` on two integer constants, or `None` when
/// the operator does not fold or the result leaves `i128`.
pub(crate) fn fold_integer(operator: &str, left: i128, right: i128) -> Option<i128> {
    match operator {
        "Plus" => left.checked_add(right),
        "Minus" => left.checked_sub(right),
        "Star" => left.checked_mul(right),
        "DIV" if right != 0 => left.checked_div_euclid(right),
        "Percent" if right != 0 => left.checked_rem_euclid(right),
        "AND" => Some(left & right),
        "OR" => Some(left | right),
        "XOR" => Some(left ^ right),
        "Power" if right >= 0 => left.checked_pow(u32::try_from(right).ok()?),
        "SHL" if (0..128).contains(&right) => left.checked_shl(u32::try_from(right).ok()?),
        "SHR" if (0..128).contains(&right) => left.checked_shr(u32::try_from(right).ok()?),
        _ => None,
    }
}

pub(crate) fn default_literal_type(ty: Type) -> Type {
    match ty {
        Type::IntegerLiteral(_) => Type::Integer(IntegerType::Int32),
        Type::FloatLiteral => Type::Float(FloatType::Float64),
        other => other,
    }
}

pub(crate) fn is_numeric(ty: &Type) -> bool {
    is_integer(ty) || is_float(ty)
}

#[must_use]
pub(crate) fn static_len(ty: &Type) -> Option<u64> {
    if is_numeric(ty) {
        return Some(1);
    }
    if let Type::Vector { dimensions, .. } = ty {
        return crate::types::dimension_product(dimensions);
    }
    None
}

#[must_use]
pub(crate) fn dimension_product(dimensions: &[u64]) -> Option<u64> {
    crate::types::dimension_product(dimensions)
}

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

pub(crate) fn host_capability_type(name: &str, span: Span) -> Result<Type, Diagnostic> {
    match crate::host_spec::capability(name) {
        Some(crate::host_spec::Capability::Args) => Ok(Type::HostArgs),
        Some(crate::host_spec::Capability::Console) => Ok(Type::HostConsole),
        Some(crate::host_spec::Capability::Clock) => Ok(Type::HostClock),
        Some(crate::host_spec::Capability::Random) => Ok(Type::HostRandom),
        Some(crate::host_spec::Capability::FileSystem) => Ok(Type::HostFileSystem),
        Some(crate::host_spec::Capability::Net) => Ok(Type::HostNet),
        Some(crate::host_spec::Capability::Exec) => Ok(Type::HostExec),
        Some(crate::host_spec::Capability::Env) => Ok(Type::HostEnv),
        Some(crate::host_spec::Capability::Config) => Ok(Type::HostConfig),
        Some(crate::host_spec::Capability::NumProcs) => Ok(Type::Function {
            parameters: Vec::new(),
            return_type: Box::new(Type::Alternative(vec![
                Type::Integer(IntegerType::Int32),
                Type::Named("Error".into()),
            ])),
        }),
        None if name == "Main" => Err(undefined_name(
            "HOST.Main",
            "withdrawn host capability; use HOST.Args",
            span,
        )),
        None => Err(undefined_name(
            format!("HOST.{name}"),
            "host capability lookup",
            span,
        )),
    }
}

pub(crate) fn length_type(ty: &Type, span: Span) -> Result<Type, Diagnostic> {
    if is_numeric(ty) {
        return Ok(Type::Integer(IntegerType::Int32));
    }
    match ty {
        Type::HostArgs
        | Type::String
        | Type::Pointer {
            length: PointerLength::Dynamic,
            ..
        } => Ok(Type::Integer(IntegerType::Int32)),
        Type::Pointer { element, .. } if is_void(element) => Ok(Type::Integer(IntegerType::Int32)),
        Type::Vector { dimensions, .. } => {
            if !dimensions.contains(&u64::MAX) {
                require_integer_fit(dimension_product(dimensions), span)?;
            }
            Ok(Type::Integer(IntegerType::Int32))
        }
        Type::Pointer {
            length: PointerLength::Fixed(length),
            ..
        } => {
            require_integer_fit(Some(*length), span)?;
            Ok(Type::Integer(IntegerType::Int32))
        }
        _ => Err(super::type_mismatch(
            "numeric, STRING, vector or pointer",
            display(ty),
            "LEN",
            span,
        )),
    }
}

pub(crate) fn require_integer_fit(value: Option<u64>, span: Span) -> Result<(), Diagnostic> {
    match value {
        Some(value) if value <= 2_147_483_647 => Ok(()),
        None | Some(_) => Err(error(
            DiagId::NUMERIC_OVERFLOW,
            "result does not fit INTEGER",
            span,
        )),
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
        // (0.6.md, "Numeric literals in alternative types").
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
                && (compatible(expected, actual)
                    || (open_first_dimension(expected_dimensions, actual_dimensions)
                        && is_float(expected)
                        && is_numeric(actual)))
        }
        (
            Type::Vector {
                element: expected,
                dimensions: expected_dimensions,
            },
            Type::Pointer {
                element: actual, ..
            },
        ) if open_first_dimension(expected_dimensions, &[u64::MAX])
            && (compatible(expected, actual) || (is_float(expected) && is_numeric(actual))) =>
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
/// `INTEGER[]` and `INTEGER[][3]` accept a vector whose first dimension
/// varies and whose remaining dimensions match (0.6.md, vectors, A8).
pub(crate) fn open_first_dimension(expected: &[u64], actual: &[u64]) -> bool {
    expected.len() == actual.len()
        && expected.first() == Some(&u64::MAX)
        && expected[1..] == actual[1..]
}

pub(crate) fn pointer_lengths_compatible(expected: PointerLength, actual: PointerLength) -> bool {
    match (expected, actual) {
        (PointerLength::One, PointerLength::One)
        | (PointerLength::Dynamic, PointerLength::Fixed(_) | PointerLength::Dynamic)
        | (PointerLength::Fixed(_), PointerLength::Dynamic) => true,
        (PointerLength::Fixed(expected), PointerLength::Fixed(actual)) => expected == actual,
        _ => false,
    }
}
pub(crate) fn is_void(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "VOID")
}
pub(crate) fn pointer_literal_length_mismatch(expected: &Type, actual: &Type) -> bool {
    matches!(
        (expected, actual),
        (
            Type::Pointer {
                length: PointerLength::Fixed(expected),
                ..
            },
            Type::Pointer {
                length: PointerLength::Fixed(actual),
                ..
            }
        ) if expected != actual
    )
}
pub(crate) fn is_integer(ty: &Type) -> bool {
    matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
        || matches!(ty, Type::Alternative(alternatives) if alternatives.iter().all(is_integer))
}
pub(crate) fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Float(_) | Type::FloatLiteral)
        || matches!(ty, Type::Alternative(alternatives) if alternatives.iter().all(is_float))
}
pub(crate) fn integer_literal(expression: &Expression) -> Option<i64> {
    let ExpressionKind::Literal(Literal::Integer(value)) = &expression.kind else {
        return None;
    };
    if let Some(value) = value.strip_prefix("0b") {
        i64::from_str_radix(value, 2).ok()
    } else if let Some(value) = value.strip_prefix("0x") {
        i64::from_str_radix(value, 16).ok()
    } else {
        value.parse().ok()
    }
}
/// The context a vector literal element names in a `TYPE_MISMATCH`.
pub(crate) const VECTOR_LITERAL_ELEMENT: &str = "vector literal element";
pub(crate) fn vector_shape(expression: &Expression) -> Option<Vec<usize>> {
    vector_shape_to_depth(expression, usize::MAX)
}

/// The shape of a bracket literal down to `depth` levels of brackets; the
/// brackets below that depth belong to the elements (a `STRUCT` literal
/// inside a vector of `STRUCT`s) and are not measured. `None` when a measured
/// level is not rectangular.
pub(crate) fn vector_shape_to_depth(expression: &Expression, depth: usize) -> Option<Vec<usize>> {
    let ExpressionKind::Vector { values } = &expression.kind else {
        return Some(Vec::new());
    };
    if depth == 0 {
        return Some(Vec::new());
    }
    let mut element_shape = None;
    for value in values {
        let shape = vector_shape_to_depth(value, depth - 1)?;
        if let Some(expected) = &element_shape {
            if expected != &shape {
                return None;
            }
        } else {
            element_shape = Some(shape);
        }
    }
    let mut shape = vec![values.len()];
    if let Some(element_shape) = element_shape {
        shape.extend(element_shape);
    }
    Some(shape)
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

pub(super) fn display(ty: &Type) -> String {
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
        Type::HostFileSystem => "HOST.FileSystem".into(),
        Type::HostNet => "HOST.Net".into(),
        Type::HostExec => "HOST.Exec".into(),
        Type::HostEnv => "HOST.Env".into(),
        Type::HostConfig => bn_types::HOST_CONFIG.into(),
        Type::Module(id) => format!("MODULE {}", id.0),
        Type::Alternative(alternatives) => alternatives
            .iter()
            .map(display)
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
                    if *dimension == u64::MAX {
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
