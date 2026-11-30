// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared language type identities used by semantic analysis and BN IR, and
//! the rules every consumer applies to them (`literals`, `alternatives`).

pub mod alternatives;
pub mod class_model;
pub mod error_codes;

pub const HOST_CONFIG: &str = "HOST.Config";
pub const HOST_CONFIG_GET: &str = "HOST.Config.Get";
pub const HOST_CONFIG_SET: &str = "HOST.Config.Set";
pub mod literals;
pub mod numeric_abi;
pub mod pointers;
pub mod random;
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
    HostFileSystem,
    HostNet,
    HostExec,
    HostEnv,
    HostConfig,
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
    if dimensions.contains(&u64::MAX) {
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
mod spelling_tests {
    use super::{IntegerType, integer_type_name, operator_spelling};

    #[test]
    fn diagnostics_spell_operators_and_types_as_source_does() {
        assert_eq!(operator_spelling("Percent"), "%");
        assert_eq!(operator_spelling("DIV"), "DIV");
        assert_eq!(operator_spelling("Star"), "*");
        assert_eq!(operator_spelling("Assign"), "=");
        assert_eq!(integer_type_name(IntegerType::Int32), "INT32");
        assert_eq!(integer_type_name(IntegerType::UInt64), "UINT64");
    }
}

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

#[cfg(test)]
mod typed_member_tests {
    use super::typed_member_public_name;

    #[test]
    fn a_typed_member_names_its_public_form() {
        assert_eq!(typed_member_public_name("ABS_INT64"), Some("ABS"));
        assert_eq!(typed_member_public_name("MIN_FLOAT32"), Some("MIN"));
        assert_eq!(typed_member_public_name("Dot_BYTE"), Some("Dot"));
        assert_eq!(typed_member_public_name("MIN_INT64_VECTOR"), Some("MIN"));
        assert_eq!(typed_member_public_name("MAX_FLOAT32_VECTOR"), Some("MAX"));
    }

    #[test]
    fn any_other_name_is_not_typed() {
        for name in [
            "ABS",
            "ABS_INTEGER",
            "ABS_FLOAT",
            "_INT64",
            "ABS_STRING",
            "StudentTPvalue",
            "MIN_VECTOR",
            "MIN_STRING_VECTOR",
        ] {
            assert_eq!(typed_member_public_name(name), None, "{name}");
        }
    }
}
