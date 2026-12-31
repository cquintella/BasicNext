// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared language type identities used by semantic analysis and BN IR, and
//! the rules every consumer applies to them (`literals`, `alternatives`).

pub mod alternatives;
pub mod class_model;
pub mod error_codes;
pub mod task_result;

pub const HOST_CONFIG: &str = "HOST.Config";
pub const HOST_CONFIG_GET: &str = "HOST.Config.Get";
pub const HOST_CONFIG_SET: &str = "HOST.Config.Set";
pub const HOST_NATIVE_HANDLE: &str = "HOST.NativeHandle";
pub mod literals;
pub mod numeric_abi;
pub mod pointers;
pub mod random;
pub mod test_word;
pub mod text;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ModuleId(pub u32);

/// Whether `test` is the name lowering emits for an imported type: the
/// simple name of a standard module, or `#<module>.<Name>` otherwise.
/// An import alias (`Log.Logger`) and a different qualifier (`Foo.Logger`)
/// are not that name.
#[must_use]
pub fn import_test_matches(module: ModuleId, name: &str, test: &str) -> bool {
    test == name || test == format!("#{}.{name}", module.0)
}

/// The dimension of a [`Type::Vector`] whose length is known only when the
/// program runs (`T[n]`, `T[]`). No written length reaches it: the parser
/// refuses one above the largest `INTEGER`.
pub const RUNTIME_DIMENSION: u64 = u64::MAX;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Type {
    Boolean,
    Integer(IntegerType),
    IntegerLiteral(String),
    Float(FloatType),
    FloatLiteral,
    String,
    Null,
    NotAvailable,
    EndOfFile,
    HostClock,
    HostRandom,
    HostConsole,
    HostKeyboard,
    HostFileSystem,
    HostNet,
    HostExec,
    HostEnv,
    HostConfig,
    HostNativeHandle,
    HostArgs,
    Named(String),
    TypeName(String),
    ImportedNamed {
        module: ModuleId,
        name: String,
    },
    ImportedTypeName {
        module: ModuleId,
        name: String,
    },
    Module(ModuleId),
    Function {
        parameters: Vec<Type>,
        return_type: Box<Type>,
    },
    Vector {
        element: Box<Type>,
        dimensions: Vec<u64>,
    },
    Pointer {
        element: Box<Type>,
        length: PointerLength,
    },
    Alternative(Vec<Type>),
    Unknown,
}

impl Type {
    /// Whether `self`, the declared result of an `ASYNC FUNCTION`, is `T` or
    /// `T OR Error` with `T` in the primitive scalar MVP set: `VOID`,
    /// `INTEGER` (`INT32`), `FLOAT` (`FLOAT64`), `STRING`, `BOOLEAN`. The
    /// task channel carries nothing else.
    #[must_use]
    pub fn is_task_result(&self) -> bool {
        task_result::scalar_tag(self).is_some()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IntegerType {
    Byte,
    Int8,
    Int16,
    Int32,
    Int64,
    UInt16,
    UInt32,
    UInt64,
}

impl IntegerType {
    /// The width in bits, for range checks, shifts and constant folding on
    /// both backends.
    #[must_use]
    pub const fn width(self) -> u8 {
        match self {
            Self::Byte | Self::Int8 => 8,
            Self::Int16 | Self::UInt16 => 16,
            Self::Int32 | Self::UInt32 => 32,
            Self::Int64 | Self::UInt64 => 64,
        }
    }

    /// The smallest and largest value of the type: the one table the
    /// frontend, both backends and the `MIN_`/`MAX_` constants read.
    #[must_use]
    pub fn range(self) -> (i128, i128) {
        match self {
            Self::Byte => (i128::from(u8::MIN), i128::from(u8::MAX)),
            Self::Int8 => (i128::from(i8::MIN), i128::from(i8::MAX)),
            Self::Int16 => (i128::from(i16::MIN), i128::from(i16::MAX)),
            Self::Int32 => (i128::from(i32::MIN), i128::from(i32::MAX)),
            Self::Int64 => (i128::from(i64::MIN), i128::from(i64::MAX)),
            Self::UInt16 => (i128::from(u16::MIN), i128::from(u16::MAX)),
            Self::UInt32 => (i128::from(u32::MIN), i128::from(u32::MAX)),
            Self::UInt64 => (i128::from(u64::MIN), i128::from(u64::MAX)),
        }
    }
}

/// Depth ceiling for canonical type formatting to prevent stack overflow on pathological nesting.
const MAX_TYPE_FORMAT_DEPTH: usize = 512;

/// The canonical `IS` test name of a `Type::Function` (`FUNCTION(INT32) AS INT32`).
/// Both the frontend lowering and the backends use this single representation.
#[must_use]
pub fn function_type_test_name(parameters: &[Type], return_type: &Type) -> String {
    let mut rendered = String::new();
    write_function_type(&mut rendered, parameters, return_type, 0);
    rendered
}

/// The `IS` test name of `ty`, by the identity of the types in it: that of a
/// vector is `ELEMENT[2][3]`, or `ELEMENT[]` for a dimension with no length.
#[must_use]
pub fn type_test_name(ty: &Type) -> String {
    let mut rendered = String::new();
    write_canonical_type(&mut rendered, ty, 0);
    rendered
}

fn write_function_type(out: &mut String, parameters: &[Type], return_type: &Type, depth: usize) {
    if depth >= MAX_TYPE_FORMAT_DEPTH {
        out.push_str("UNKNOWN");
        return;
    }
    out.push_str("FUNCTION");
    out.push('(');
    for (index, parameter) in parameters.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        write_canonical_type(out, parameter, depth + 1);
    }
    out.push(')');
    out.push(' ');
    out.push_str("AS");
    out.push(' ');
    write_canonical_type(out, return_type, depth + 1);
}

/// Deterministic 64-bit signature identity for a `Type::Function`, stored in the
/// spare `i64` payload slot of a general alternative so distinct function-type
/// members of one alternative remain distinguishable under `IS`.
#[must_use]
pub fn function_signature_id(parameters: &[Type], return_type: &Type) -> i64 {
    let canonical = function_type_test_name(parameters, return_type);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    i64::from_ne_bytes(hash.to_ne_bytes())
}

fn write_host_type(out: &mut String, capability: &str) {
    let prefix = HOST_CONFIG.split_once('.').map_or(HOST_CONFIG, |(p, _)| p);
    out.push_str(prefix);
    out.push('.');
    out.push_str(capability);
}

fn write_canonical_type(out: &mut String, ty: &Type, depth: usize) {
    if depth >= MAX_TYPE_FORMAT_DEPTH {
        out.push_str("UNKNOWN");
        return;
    }
    match ty {
        Type::Named(name) | Type::TypeName(name) => out.push_str(name),
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            out.push('#');
            out.push_str(&module.0.to_string());
            out.push('.');
            out.push_str(name);
        }
        Type::Boolean => out.push_str("BOOLEAN"),
        Type::Integer(kind) => out.push_str(integer_type_name(*kind)),
        Type::IntegerLiteral(_) => out.push_str("INT32"),
        Type::Float(kind) => out.push_str(float_type_name(*kind)),
        Type::FloatLiteral => out.push_str("FLOAT64"),
        Type::String => out.push_str("STRING"),
        Type::Null => out.push_str("NULL"),
        Type::NotAvailable => out.push_str("NA"),
        Type::EndOfFile => out.push_str("EOF"),
        Type::HostClock => write_host_type(out, "Clock"),
        Type::HostRandom => write_host_type(out, "Random"),
        Type::HostConsole => write_host_type(out, "Console"),
        Type::HostKeyboard => write_host_type(out, "Keyboard"),
        Type::HostFileSystem => write_host_type(out, "FileSystem"),
        Type::HostNet => write_host_type(out, "Net"),
        Type::HostExec => write_host_type(out, "Exec"),
        Type::HostEnv => write_host_type(out, "Env"),
        Type::HostConfig => out.push_str(HOST_CONFIG),
        Type::HostNativeHandle => out.push_str(HOST_NATIVE_HANDLE),
        Type::HostArgs => write_host_type(out, "Args"),
        Type::Module(id) => {
            out.push_str("MODULE");
            out.push(' ');
            out.push_str(&id.0.to_string());
        }
        Type::Alternative(alternatives) => {
            // Alternative membership is order-independent (0.7.md), so sort
            // canonical member spellings before joining.
            let mut members: Vec<String> = alternatives
                .iter()
                .map(|member| {
                    let mut rendered = String::new();
                    let grouped = matches!(member, Type::Function { .. });
                    if grouped {
                        rendered.push('(');
                    }
                    write_canonical_type(&mut rendered, member, depth + 1);
                    if grouped {
                        rendered.push(')');
                    }
                    rendered
                })
                .collect();
            members.sort();
            for (index, member) in members.iter().enumerate() {
                if index > 0 {
                    out.push(' ');
                    out.push_str("OR");
                    out.push(' ');
                }
                out.push_str(member);
            }
        }
        Type::Function {
            parameters,
            return_type,
        } => write_function_type(out, parameters, return_type, depth + 1),
        Type::Vector {
            element,
            dimensions,
        } => {
            write_canonical_type(out, element, depth + 1);
            for dimension in dimensions {
                if *dimension == RUNTIME_DIMENSION {
                    out.push_str("[]");
                } else {
                    out.push('[');
                    out.push_str(&dimension.to_string());
                    out.push(']');
                }
            }
        }
        Type::Pointer { element, length } => {
            out.push_str("POINTER");
            out.push(' ');
            out.push_str("TO");
            out.push(' ');
            write_canonical_type(out, element, depth + 1);
            match length {
                PointerLength::One => {}
                PointerLength::Fixed(length) => {
                    out.push('[');
                    out.push_str(&length.to_string());
                    out.push(']');
                }
                PointerLength::Dynamic => out.push_str("[]"),
            }
        }
        Type::Unknown => out.push_str("UNKNOWN"),
    }
}

/// The scalar type an `IS` test name denotes (`x IS INTEGER`), for both
/// backends: `INTEGER` is `INT32` and `TIMESTAMP` is `INT64`.
#[must_use]
pub fn scalar_test_type(test: &str) -> Option<Type> {
    Some(match test {
        "INTEGER" | "INT32" => Type::Integer(IntegerType::Int32),
        "BYTE" => Type::Integer(IntegerType::Byte),
        "INT8" => Type::Integer(IntegerType::Int8),
        "INT16" => Type::Integer(IntegerType::Int16),
        "INT64" | "TIMESTAMP" => Type::Integer(IntegerType::Int64),
        "UINT16" => Type::Integer(IntegerType::UInt16),
        "UINT32" => Type::Integer(IntegerType::UInt32),
        "UINT64" => Type::Integer(IntegerType::UInt64),
        "FLOAT" | "FLOAT64" => Type::Float(FloatType::Float64),
        "FLOAT32" => Type::Float(FloatType::Float32),
        "BOOLEAN" => Type::Boolean,
        "STRING" => Type::String,
        _ => return None,
    })
}

/// The source spelling of an IR operator name (`Percent` is `%`), for
/// diagnostics on both backends.
#[must_use]
pub fn operator_spelling(operator: &str) -> &str {
    match operator {
        "Percent" => "%",
        "Slash" => "/",
        "Plus" => "+",
        "Minus" => "-",
        "Star" => "*",
        "Power" => "**",
        "Assign" => "=",
        "NotEqual" => "<>",
        "Less" => "<",
        "LessEqual" => "<=",
        "Greater" => ">",
        "GreaterEqual" => ">=",
        other => other,
    }
}

/// The canonical BN name of a floating-point type (`TYPEOF`).
#[must_use]
pub const fn float_type_name(kind: FloatType) -> &'static str {
    match kind {
        FloatType::Float32 => "FLOAT32",
        FloatType::Float64 => "FLOAT64",
    }
}

/// The BN spelling of an integer type (`INT32`), for diagnostics on both
/// backends.
#[must_use]
pub const fn integer_type_name(kind: IntegerType) -> &'static str {
    match kind {
        IntegerType::Byte => "BYTE",
        IntegerType::Int8 => "INT8",
        IntegerType::Int16 => "INT16",
        IntegerType::Int32 => "INT32",
        IntegerType::Int64 => "INT64",
        IntegerType::UInt16 => "UINT16",
        IntegerType::UInt32 => "UINT32",
        IntegerType::UInt64 => "UINT64",
    }
}

#[must_use]
pub const fn integer_byte_size(kind: IntegerType) -> u64 {
    match kind {
        IntegerType::Byte | IntegerType::Int8 => 1,
        IntegerType::Int16 | IntegerType::UInt16 => 2,
        IntegerType::Int32 | IntegerType::UInt32 => 4,
        IntegerType::Int64 | IntegerType::UInt64 => 8,
    }
}

#[must_use]
pub fn dimension_product(dimensions: &[u64]) -> Option<u64> {
    if dimensions.contains(&RUNTIME_DIMENSION) {
        return None;
    }
    dimensions
        .iter()
        .try_fold(1u64, |product, dimension| product.checked_mul(*dimension))
}

#[must_use]
pub fn static_size_of(ty: &Type) -> Option<u64> {
    match ty {
        Type::Boolean => Some(1),
        Type::Integer(kind) => Some(integer_byte_size(*kind)),
        Type::IntegerLiteral(_) | Type::Float(FloatType::Float32) => Some(4),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => Some(8),
        Type::Named(name) if name == "DATE" || name == "TIME" => Some(4),
        Type::Vector {
            element,
            dimensions,
        } => static_size_of(element)
            .and_then(|element| dimension_product(dimensions)?.checked_mul(element)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FloatType {
    Float32,
    Float64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerLength {
    One,
    Fixed(u64),
    Dynamic,
}

#[cfg(test)]
#[path = "lib_spelling_tests.rs"]
mod spelling_tests;

/// The canonical numeric type words a typed library member ends with
/// (`ABS_INT64`): one word per numeric type, no alias (`INTEGER`, `FLOAT`).
const TYPED_MEMBER_WORDS: [&str; 10] = [
    "BYTE", "INT8", "INT16", "INT32", "INT64", "UINT16", "UINT32", "UINT64", "FLOAT32", "FLOAT64",
];

/// The separator between a typed member's public name and its type word.
const TYPED_MEMBER_SEPARATOR: char = '_';

/// The last word of a typed member that takes one numeric vector
/// (`MIN_INT64_VECTOR`).
const TYPED_VECTOR_SUFFIX: &str = "_VECTOR";

/// The public member a typed library member serves (`ABS_INT64` → `ABS`):
/// a typed member is `<Public>_<TYPE>`, `TYPE` a canonical numeric type
/// word, or `<Public>_<TYPE>_VECTOR` for its one-vector form. `None` for any
/// other name.
#[must_use]
pub fn typed_member_public_name(name: &str) -> Option<&str> {
    let name = name.strip_suffix(TYPED_VECTOR_SUFFIX).unwrap_or(name);
    let (public, word) = name.rsplit_once(TYPED_MEMBER_SEPARATOR)?;
    (!public.is_empty() && TYPED_MEMBER_WORDS.contains(&word)).then_some(public)
}

/// The canonical numeric type word of a typed library member
/// (`ABS_BYTE` → `BYTE`, `MIN_FLOAT32_VECTOR` → `FLOAT32`), or `None` for any
/// other member name.
#[must_use]
pub fn typed_member_type_word(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(TYPED_VECTOR_SUFFIX).unwrap_or(name);
    let (public, word) = name.rsplit_once(TYPED_MEMBER_SEPARATOR)?;
    if public.is_empty() {
        return None;
    }
    TYPED_MEMBER_WORDS
        .iter()
        .copied()
        .find(|candidate| *candidate == word)
}

#[cfg(test)]
#[path = "lib_typed_member_tests.rs"]
mod typed_member_tests;
