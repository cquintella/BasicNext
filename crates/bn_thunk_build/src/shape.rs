// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One thunk, as the descriptor record and the module's declaration
//! describe it together. A word the module does not declare compatibly is an
//! error, so a descriptor that drifted from its module fails the build.

use bn_ir::binding::{
    AbiType, BindingTable, MemberBinding, NativeBinding, Receiver, ResultConvention,
};
use bn_types::{Type, scalar_test_type};

use crate::module::{ModuleSource, Signature, StructDef};

/// Where a thunk's symbol is defined.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Callee {
    /// A Rust `extern "C" fn` at this path (`super`, `crate::abi`), called
    /// as a safe function.
    Rust(String),
    /// A C function linked into the same binary; the thunk declares it in an
    /// `unsafe extern "C"` block.
    C,
}

/// One parameter word of a thunk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Param {
    /// `int32_t`.
    Int32,
    /// `int64_t`.
    Int64,
    /// `double`.
    Float64,
    /// A boolean as `int32_t`.
    Boolean,
    /// A borrowed STRING.
    String,
    /// An endpoint (`address: *const c_char, port: i32`).
    Endpoint,
    /// A CIDR (`net: *const c_char, prefix: i32`).
    Cidr,
    /// A network address (`*const c_char`).
    Address,
    /// A counted handle.
    Handle,
    /// An exported struct, passed as its fields.
    Struct(StructDef),
    /// A vector of the element type named here.
    Vector(String),
    /// A writable `POINTER TO T[]` region of the numeric element type named
    /// here.
    Region(String),
    /// An asynchronous task callback and its packed argument slice.
    Callback,
}

/// The result convention of a thunk, one per `ResultShape`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[expect(
    missing_docs,
    reason = "each variant is the ResultShape of the same name"
)]
pub enum Return {
    Status,
    Void,
    VoidOrError,
    Int32,
    Int64,
    Float64,
    Boolean,
    String,
    Handle,
    StringOrError,
    AddressOrError,
    HandleOrError,
    Int64OrError,
    Float64OrError,
    BooleanOrError,
    Float64OrNa,
    Int64OrNaOrError,
    Float64OrNaOrError,
    StringOrNaOrError,
    BooleanOrNaOrError,
    ErrorOrNa,
}

/// One thunk to generate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thunk {
    /// The native symbol.
    pub symbol: String,
    /// The parameter words after the context; an instance member's receiver
    /// handle first.
    pub params: Vec<Param>,
    /// The result convention.
    pub result: Return,
    /// The declared scalar result type of a numeric result; empty otherwise.
    pub declared: String,
    /// Where the symbol is defined.
    pub callee: Callee,
}

/// The thunks of every native record and every handle hook of `table`, in
/// descriptor order.
///
/// # Errors
///
/// Returns the first record that has no declaration in `module` or whose
/// words the declaration does not match.
pub fn library_thunks(
    table: &BindingTable,
    module: &ModuleSource,
    callee: &Callee,
) -> Result<Vec<Thunk>, String> {
    let mut thunks = Vec::new();
    for (member, binding) in &table.members {
        let MemberBinding::Native(native) = binding else {
            continue;
        };
        let signature = module
            .signature(member)
            .ok_or_else(|| format!("{member}: the module declares no such member"))?;
        let thunk = native_thunk(native, signature, module, callee)?;
        // Members may share a symbol only with one thunk: the same words and the
        // same declared result.
        match thunks
            .iter()
            .find(|known: &&Thunk| known.symbol == thunk.symbol)
        {
            Some(known) if *known == thunk => {}
            Some(_) => {
                return Err(format!(
                    "{member}: {} serves another member with another shape",
                    thunk.symbol
                ));
            }
            None => thunks.push(thunk),
        }
    }
    for handle in table.handles.values() {
        let bn_ir::binding::HandleBinding::Hooks { retain, release } = handle else {
            continue;
        };
        for symbol in [retain, release] {
            // A hook that is also a member (`Close`) has the member's thunk:
            // `VOID OR Error` of one handle is the hook's status call.
            if !thunks.iter().any(|thunk| thunk.symbol == *symbol) {
                thunks.push(hook_thunk(symbol, callee));
            }
        }
    }
    Ok(thunks)
}

/// The thunk of a retain or release hook: one handle, a status.
#[must_use]
pub fn hook_thunk(symbol: &str, callee: &Callee) -> Thunk {
    Thunk {
        symbol: symbol.to_owned(),
        params: vec![Param::Handle],
        result: Return::Status,
        declared: String::new(),
        callee: callee.clone(),
    }
}

/// The thunk of one native record, checked against its declaration.
///
/// # Errors
///
/// Returns why the record and the declaration disagree, or the shape the
/// generator does not serve.
pub fn native_thunk(
    native: &NativeBinding,
    signature: &Signature,
    module: &ModuleSource,
    callee: &Callee,
) -> Result<Thunk, String> {
    let symbol = &native.symbol;
    if native.parameters.len() != signature.parameters.len() {
        return Err(format!(
            "{symbol} has {} words and {} declared parameters",
            native.parameters.len(),
            signature.parameters.len()
        ));
    }
    let mut params = Vec::new();
    if native.receiver == Receiver::Instance {
        params.push(Param::Handle);
    }
    for (abi, declared) in native.parameters.iter().zip(&signature.parameters) {
        params.push(param(symbol, *abi, declared, module)?);
    }
    let (result, numeric) = result(symbol, native.result, &signature.result)?;
    let handle = matches!(result, Return::Handle | Return::HandleOrError);
    Ok(Thunk {
        symbol: symbol.clone(),
        params,
        result,
        // A number keeps its declared type; a handle names its class, with
        // the library that owns it when that is another one.
        declared: if numeric {
            signature.result.clone()
        } else if handle && !signature.result.is_empty() {
            module.qualified(&signature.result)
        } else {
            String::new()
        },
        callee: callee.clone(),
    })
}

/// How the module spells a writable region parameter.
const REGION_PREFIX: &str = "POINTER TO ";

fn is_integer(declared: &str) -> bool {
    matches!(scalar_test_type(declared), Some(Type::Integer(_)))
}

fn is_float(declared: &str) -> bool {
    matches!(scalar_test_type(declared), Some(Type::Float(_)))
}

/// `DATE` and `TIME` cross as `int32_t` (days, and the time of day).
fn is_temporal(declared: &str) -> bool {
    matches!(declared, "DATE" | "TIME")
}

fn param(
    symbol: &str,
    abi: AbiType,
    declared: &str,
    module: &ModuleSource,
) -> Result<Param, String> {
    let mismatch = || format!("{symbol}: word {abi:?} declared as {declared}");
    Ok(match abi {
        AbiType::Int32 if is_integer(declared) || is_temporal(declared) => Param::Int32,
        AbiType::Int64 if is_integer(declared) => Param::Int64,
        AbiType::Float64 if is_float(declared) => Param::Float64,
        AbiType::Boolean if declared == "BOOLEAN" => Param::Boolean,
        AbiType::String if declared == "STRING" || declared == "STRING OR NULL" => Param::String,
        AbiType::Endpoint if matches!(declared, "ENDPOINT" | "Net.Endpoint") => Param::Endpoint,
        AbiType::Cidr if matches!(declared, "CIDR" | "Net.CIDR") => Param::Cidr,
        AbiType::Address if matches!(declared, "ADDRESS" | "Net.Address") => Param::Address,
        AbiType::Handle if scalar_test_type(declared).is_none() && !declared.contains('[') => {
            Param::Handle
        }
        AbiType::Struct => {
            Param::Struct(module.struct_def(declared).cloned().ok_or_else(mismatch)?)
        }
        AbiType::Vector => match region_element(declared) {
            Some(element) => Param::Region(element),
            None => Param::Vector(vector_element(declared).ok_or_else(mismatch)?),
        },
        AbiType::Callback if declared.starts_with("FUNCTION(") => Param::Callback,
        _ => return Err(mismatch()),
    })
}

/// The numeric element type of a writable `POINTER TO T[]` region.
fn region_element(declared: &str) -> Option<String> {
    let rest = declared.strip_prefix(REGION_PREFIX)?;
    let element = rest.strip_suffix("[]")?.trim();
    (is_integer(element) || is_float(element)).then(|| element.to_owned())
}

/// The element type of a `T[]` or `T[n]` vector whose element is a number,
/// a `BOOLEAN` or a `STRING`. A `POINTER TO T[]` region is not a vector.
fn vector_element(declared: &str) -> Option<String> {
    let (element, rest) = declared.split_once('[')?;
    let element = element.trim();
    if !rest.ends_with(']') || element.contains(' ') {
        return None;
    }
    let served =
        is_integer(element) || is_float(element) || matches!(element, "BOOLEAN" | "STRING");
    served.then(|| element.to_owned())
}

/// The convention and whether the declared result is a number whose type
/// the thunk records.
fn result(
    symbol: &str,
    convention: ResultConvention,
    declared: &str,
) -> Result<(Return, bool), String> {
    let integer = is_integer(declared) || is_temporal(declared);
    let float = is_float(declared);
    let boolean = declared == "BOOLEAN";
    let string = declared == "STRING";
    let handle = scalar_test_type(declared).is_none()
        && !is_temporal(declared)
        && declared != "VOID"
        && !declared.is_empty();
    let constructor = declared.is_empty();
    // A `stop` member crosses as `T OR Error`: a status and the value through
    // the last parameter. Only the host's reading of a failure differs.
    let crossing = match convention {
        ResultConvention::ValueOrStop(value) => ResultConvention::ValueOrError(value),
        other => other,
    };
    let shape = match crossing {
        ResultConvention::Void => Some(Return::Void),
        ResultConvention::VoidOrError => Some(Return::VoidOrError),
        ResultConvention::Value(AbiType::Int32) if integer => Some(Return::Int32),
        ResultConvention::Value(AbiType::Int64) if integer => Some(Return::Int64),
        ResultConvention::Value(AbiType::Float64) if float => Some(Return::Float64),
        ResultConvention::Value(AbiType::Boolean) if boolean => Some(Return::Boolean),
        ResultConvention::Value(AbiType::String) if string => Some(Return::String),
        ResultConvention::Value(AbiType::Handle) if handle || constructor => Some(Return::Handle),
        ResultConvention::ValueOrError(AbiType::String) if string => Some(Return::StringOrError),
        ResultConvention::ValueOrError(AbiType::Address)
            if matches!(declared, "ADDRESS" | "Net.Address") =>
        {
            Some(Return::AddressOrError)
        }
        ResultConvention::ValueOrError(AbiType::Handle) if handle || constructor => {
            Some(Return::HandleOrError)
        }
        ResultConvention::ValueOrError(AbiType::Int64) if integer => Some(Return::Int64OrError),
        ResultConvention::ValueOrError(AbiType::Float64) if float => Some(Return::Float64OrError),
        ResultConvention::ValueOrError(AbiType::Boolean) if boolean => Some(Return::BooleanOrError),
        ResultConvention::ValueOrNa(AbiType::Float64) if float => Some(Return::Float64OrNa),
        ResultConvention::ValueOrNaOrError(AbiType::Int64) if integer => {
            Some(Return::Int64OrNaOrError)
        }
        ResultConvention::ValueOrNaOrError(AbiType::Float64) if float => {
            Some(Return::Float64OrNaOrError)
        }
        ResultConvention::ValueOrNaOrError(AbiType::String) if string => {
            Some(Return::StringOrNaOrError)
        }
        ResultConvention::ValueOrNaOrError(AbiType::Boolean) if boolean => {
            Some(Return::BooleanOrNaOrError)
        }
        ResultConvention::ErrorOrNa if matches!(declared, "Error OR NA" | "NA OR Error") => {
            Some(Return::ErrorOrNa)
        }
        _ => None,
    };
    let shape =
        shape.ok_or_else(|| format!("{symbol}: result {convention:?} declared as {declared}"))?;
    Ok((shape, integer || float))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\
IMPORT BNData AS Data\n\
EXPORT CLASS Shapes\n\
    PUBLIC FUNCTION Frame() AS Data.DataFrame OR Error\n\
    END FUNCTION\n\
    PUBLIC STATIC FUNCTION Sum(values AS INTEGER[], scale AS FLOAT) AS INT64 OR NA OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION Fill(dest AS POINTER TO INTEGER[]) AS VOID OR Error\n\
    END FUNCTION\n\
    PUBLIC FUNCTION Name() AS STRING\n\
    END FUNCTION\n\
END CLASS\n";

    fn thunk_of(record: &str) -> Result<Thunk, String> {
        let table =
            BindingTable::parse(&format!("binding\t1\nabi\t0\narchive\tshapes\n{record}\n"))
                .map_err(|error| format!("{error:?}"))?;
        let module = ModuleSource::parse(SOURCE)?;
        library_thunks(&table, &module, &Callee::C)?
            .into_iter()
            .next()
            .ok_or_else(|| "no thunk".to_owned())
    }

    #[test]
    fn a_vector_and_a_tri_state_result_keep_their_declared_types() {
        let thunk =
            thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\ti64|na|error").expect("thunk");
        assert_eq!(
            thunk.params,
            [Param::Vector("INTEGER".to_owned()), Param::Float64]
        );
        assert_eq!(thunk.result, Return::Int64OrNaOrError);
        assert_eq!(thunk.declared, "INT64");
    }

    #[test]
    fn an_instance_member_takes_its_receiver_first() {
        let thunk = thunk_of("native\tShapes.Name\tname\tself\t-\tstring").expect("thunk");
        assert_eq!(thunk.params, [Param::Handle]);
        assert_eq!(thunk.result, Return::String);
        assert!(thunk.declared.is_empty());
    }

    #[test]
    fn a_word_the_module_does_not_declare_is_refused() {
        assert!(thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,i64\ti64|na|error").is_err());
        assert!(thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\tf64|na|error").is_err());
        assert!(thunk_of("native\tShapes.Name\tname\tself\t-\ti64").is_err());
    }

    #[test]
    fn a_handle_result_names_its_class_and_the_library_that_owns_it() {
        let thunk = thunk_of("native\tShapes.Frame\tframe\tself\t-\thandle|error").expect("thunk");
        assert_eq!(thunk.result, Return::HandleOrError);
        assert_eq!(thunk.declared, "BNData.DataFrame");
    }

    #[test]
    fn a_stop_member_crosses_as_a_status_and_an_out_value() {
        let thunk =
            thunk_of("native\tShapes.Sum\tsum\tstatic\tvector,f64\ti64|stop:NUMERIC_OVERFLOW")
                .expect("thunk");
        assert_eq!(thunk.result, Return::Int64OrError);
        assert_eq!(thunk.declared, "INT64");
    }

    #[test]
    fn a_numeric_region_is_a_writable_region() {
        let thunk = thunk_of("native\tShapes.Fill\tfill\tself\tvector\tvoid|error").expect("thunk");
        assert_eq!(
            thunk.params,
            [Param::Handle, Param::Region("INTEGER".to_owned())]
        );
    }
}
