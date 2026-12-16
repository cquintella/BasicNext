// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;
use bn_ir::binding::ResultConvention;

#[test]
fn dynamic_shape_preserves_region_and_vector_element_types_and_rejects_unsupported() {
    let region = NativeBinding {
        symbol: "bn_probe_copy_float".to_owned(),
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
        symbol: "bn_probe_mean".to_owned(),
        parameters: vec![AbiType::Vector],
        declared_parameters: vec!["FLOAT".to_owned()],
        result: ResultConvention::Value(AbiType::Float64),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    let (params, _) = dynamic_shape(&vector).expect("vector shape supported");
    assert_eq!(params, vec![Word::Vector("FLOAT")]);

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

    let unsupported_arity = NativeBinding {
        symbol: "bn_too_many_args".to_owned(),
        parameters: vec![AbiType::Int32; 9],
        declared_parameters: Vec::new(),
        result: ResultConvention::Void,
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    assert!(
        dynamic_shape(&unsupported_arity).is_none(),
        "unsupported arity must fail at load_dynamic, not runtime"
    );
}
