// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static-thunk and dynamically-loaded symbol targets shared by
//! [`super::NativeProvider`].

use bn_abi::bn_ctx;
use bn_abi::thunk::{Argument, Entry, Failure, ResultShape, Value, Word};
use bn_ir::binding::{AbiType, NativeBinding, Receiver, ResultConvention};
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
    let mut parameters = Vec::with_capacity(native.argument_count());
    if native.receiver == Receiver::Instance {
        parameters.push(Word::Handle);
    }
    for param in &native.parameters {
        parameters.push(word_for_abi(*param)?);
    }
    let result = result_shape_for_convention(native.result)?;
    Some(EntryTarget::Dynamic {
        symbol: native.symbol.clone(),
        ptr,
        parameters,
        result,
        declared,
    })
}

fn word_for_abi(abi: AbiType) -> Option<Word> {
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
        AbiType::Callback => Word::Callback,
        AbiType::Vector => Word::Vector("INTEGER"),
        AbiType::Bytes | AbiType::Struct => return None,
    })
}

fn result_shape_for_convention(convention: ResultConvention) -> Option<ResultShape> {
    Some(match convention {
        ResultConvention::Void => ResultShape::Void,
        ResultConvention::VoidOrError => ResultShape::VoidOrError,
        ResultConvention::ErrorOrNa => ResultShape::ErrorOrNa,
        ResultConvention::Value(AbiType::Int32) => ResultShape::Int32,
        ResultConvention::Value(AbiType::Int64) => ResultShape::Int64,
        ResultConvention::Value(AbiType::Float64) => ResultShape::Float64,
        ResultConvention::Value(AbiType::Boolean) => ResultShape::Boolean,
        ResultConvention::Value(AbiType::String) => ResultShape::String,
        ResultConvention::Value(AbiType::Address) => ResultShape::Address,
        ResultConvention::Value(AbiType::Handle) => ResultShape::Handle,
        ResultConvention::ValueOrError(AbiType::Int64)
        | ResultConvention::ValueOrStop(AbiType::Int64) => ResultShape::Int64OrError,
        ResultConvention::ValueOrError(AbiType::Float64)
        | ResultConvention::ValueOrStop(AbiType::Float64) => ResultShape::Float64OrError,
        ResultConvention::ValueOrError(AbiType::Boolean)
        | ResultConvention::ValueOrStop(AbiType::Boolean) => ResultShape::BooleanOrError,
        ResultConvention::ValueOrError(AbiType::String)
        | ResultConvention::ValueOrStop(AbiType::String) => ResultShape::StringOrError,
        ResultConvention::ValueOrError(AbiType::Address)
        | ResultConvention::ValueOrStop(AbiType::Address) => ResultShape::AddressOrError,
        ResultConvention::ValueOrError(AbiType::Handle)
        | ResultConvention::ValueOrStop(AbiType::Handle) => ResultShape::HandleOrError,
        ResultConvention::ValueOrNa(AbiType::Float64) => ResultShape::Float64OrNa,
        ResultConvention::ValueOrNaOrError(AbiType::Int64) => ResultShape::Int64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Float64) => ResultShape::Float64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Boolean) => ResultShape::BooleanOrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::String) => ResultShape::StringOrNaOrError,
        _ => return None,
    })
}
