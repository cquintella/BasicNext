// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static-thunk and dynamically-loaded symbol targets shared by
//! [`super::NativeProvider`].

use bn_abi::bn_ctx;
use bn_abi::thunk::{Argument, Entry, Failure, ResultShape, Value, Word};
use bn_ir::binding::{AbiType, NativeBinding, Receiver};
use bn_native_loader::{LoadedProvider, SymbolPtr};

/// One native callable inside [`super::NativeProvider`]: either a compiled
/// static thunk entry or a symbol pointer resolved from a shared object.
#[derive(Clone, Debug)]
pub(super) enum EntryTarget {
    Static(&'static Entry),
    Dynamic {
        symbol: String,
        ptr: SymbolPtr,
        parameters: Vec<Word>,
        result: ResultShape,
        declared: String,
    },
}

impl EntryTarget {
    pub(super) fn symbol(&self) -> &str {
        match self {
            Self::Static(entry) => entry.symbol(),
            Self::Dynamic { symbol, .. } => symbol,
        }
    }

    pub(super) fn parameters(&self) -> &[Word] {
        match self {
            Self::Static(entry) => entry.parameters(),
            Self::Dynamic { parameters, .. } => parameters,
        }
    }

    pub(super) const fn result(&self) -> ResultShape {
        match self {
            Self::Static(entry) => entry.result(),
            Self::Dynamic { result, .. } => *result,
        }
    }

    pub(super) fn declared(&self) -> &str {
        match self {
            Self::Static(entry) => entry.declared(),
            Self::Dynamic { declared, .. } => declared,
        }
    }

    pub(super) fn call(&self, ctx: &bn_ctx, args: &[Argument]) -> Result<Value, Failure> {
        match self {
            Self::Static(entry) => entry.call(ctx, args),
            Self::Dynamic { ptr, result, .. } => {
                crate::library_call::invoke_dynamic_symbol(*ptr, ctx, args, *result)
            }
        }
    }
}

pub(super) fn dynamic_entry(
    native: &NativeBinding,
    loaded: &LoadedProvider,
    declared: String,
) -> Option<EntryTarget> {
    let ptr = loaded.symbol(&native.symbol)?;
    let (parameters, result) = dynamic_shape(native)?;
    Some(EntryTarget::Dynamic {
        symbol: native.symbol.clone(),
        ptr,
        parameters,
        result,
        declared,
    })
}

pub(super) fn dynamic_shape(native: &NativeBinding) -> Option<(Vec<Word>, ResultShape)> {
    let mut parameters = Vec::with_capacity(native.argument_count());
    if native.receiver == Receiver::Instance {
        parameters.push(Word::Handle);
    }
    for (index, param) in native.parameters.iter().enumerate() {
        let declared = native
            .declared_parameters
            .get(index)
            .map_or("", String::as_str);
        parameters.push(word_for_abi(*param, declared)?);
    }
    let result = super::result_shape(native.result)?;
    if !bn_native_loader::supports_signature(&parameters, result) {
        return None;
    }
    Some((parameters, result))
}

fn word_for_abi(abi: AbiType, declared: &str) -> Option<Word> {
    Some(match abi {
        AbiType::Int32 => Word::Int32,
        AbiType::Int64 => Word::Int64,
        AbiType::Float64 => Word::Float64,
        AbiType::Boolean => Word::Boolean,
        AbiType::String => Word::String,
        AbiType::Address => Word::Address,
        AbiType::Handle => Word::Handle,
        AbiType::Endpoint => Word::Endpoint,
        AbiType::Cidr => Word::Cidr,
        AbiType::Vector => Word::Vector(canonical_vector_element(declared)?),
        AbiType::Region => {
            let element = canonical_vector_element(declared)?;
            if !crate::native_vector::Layout::of(element)
                .is_some_and(crate::native_vector::Layout::is_number)
            {
                return None;
            }
            Word::Region(element)
        }
        AbiType::Callback | AbiType::Bytes | AbiType::Struct => return None,
    })
}

fn canonical_vector_element(declared: &str) -> Option<&'static str> {
    Some(match declared {
        "" | "INTEGER" | "INT32" => "INTEGER",
        "BYTE" => "BYTE",
        "INT8" => "INT8",
        "INT16" => "INT16",
        "INT64" => "INT64",
        "UINT16" => "UINT16",
        "UINT32" => "UINT32",
        "UINT64" => "UINT64",
        "FLOAT" | "FLOAT64" => "FLOAT",
        "FLOAT32" => "FLOAT32",
        "BOOLEAN" => "BOOLEAN",
        "STRING" => "STRING",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "dynamic_tests.rs"]
mod tests;
