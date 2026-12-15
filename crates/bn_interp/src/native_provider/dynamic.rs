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
    let result = result_shape_for_convention(native.result)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_shape_preserves_region_and_vector_element_types_and_rejects_unsupported() {
        let region = NativeBinding {
            symbol: "bn_data_copy_float".to_owned(),
            parameters: vec![AbiType::Region],
            declared_parameters: vec!["FLOAT".to_owned()],
            result: ResultConvention::VoidOrError,
            receiver: Receiver::Instance,
            stops: Vec::new(),
            declared_result: String::new(),
        };
        let (params, result) = dynamic_shape(&region).expect("region shape supported");
        assert_eq!(params, vec![Word::Handle, Word::Region("FLOAT")]);
        assert_eq!(result, ResultShape::VoidOrError);

        let vector = NativeBinding {
            symbol: "bn_math_mean".to_owned(),
            parameters: vec![AbiType::Vector],
            declared_parameters: vec!["FLOAT".to_owned()],
            result: ResultConvention::Value(AbiType::Float64),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_result: String::new(),
        };
        let (params, _) = dynamic_shape(&vector).expect("vector shape supported");
        assert_eq!(params, vec![Word::Vector("FLOAT")]);

        // Verify an empty FLOAT[] packed via Layout::of("FLOAT") yields elem_code == 9 (FLOAT64), not 3 (INT32).
        let layout = crate::native_vector::Layout::of("FLOAT").expect("FLOAT layout");
        let mut held = Vec::new();
        let span = crate::native_provider::call_span();
        let packed = layout
            .pack(&[], &mut held, span)
            .expect("pack empty FLOAT[]");
        let vec_arg = packed.argument(layout, span).expect("empty argument");
        assert_eq!(vec_arg.element, 9);
        assert_eq!(vec_arg.length, 0);
        assert!(vec_arg.pointer.is_null());

        let non_numeric_region = NativeBinding {
            symbol: "bn_bad_region".to_owned(),
            parameters: vec![AbiType::Region],
            declared_parameters: vec!["STRING".to_owned()],
            result: ResultConvention::Void,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_result: String::new(),
        };
        assert!(dynamic_shape(&non_numeric_region).is_none());

        let callback = NativeBinding {
            symbol: "bn_cb".to_owned(),
            parameters: vec![AbiType::Callback],
            declared_parameters: vec![String::new()],
            result: ResultConvention::Void,
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_result: String::new(),
        };
        assert!(dynamic_shape(&callback).is_none());
    }
}
