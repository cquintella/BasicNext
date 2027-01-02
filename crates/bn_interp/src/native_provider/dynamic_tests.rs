// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;
use bn_ir::binding::ResultConvention;

use super::super::StructLayouts;

#[test]
fn dynamic_shape_preserves_region_and_vector_element_types_and_rejects_unsupported() {
    let no_structs = StructLayouts::new();
    let region = NativeBinding {
        symbol: "bn_probe_copy_float".to_owned(),
        parameters: vec![AbiType::Region],
        declared_parameters: vec!["FLOAT".to_owned()],
        result: ResultConvention::VoidOrError,
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    let shape = dynamic_shape(&region, &no_structs).expect("region shape supported");
    assert_eq!(shape.parameters, vec![Word::Handle, Word::Region("FLOAT")]);
    assert_eq!(shape.result, ResultShape::VoidOrError);

    let vector = NativeBinding {
        symbol: "bn_probe_mean".to_owned(),
        parameters: vec![AbiType::Vector],
        declared_parameters: vec!["FLOAT".to_owned()],
        result: ResultConvention::Value(AbiType::Float64),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    let shape = dynamic_shape(&vector, &no_structs).expect("vector shape supported");
    assert_eq!(shape.parameters, vec![Word::Vector("FLOAT")]);

    let layout = crate::native_vector::Layout::of("FLOAT").expect("FLOAT layout");
    let mut held = Vec::new();
    let span = bn_source::Span::unknown();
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
    assert!(dynamic_shape(&non_numeric_region, &no_structs).is_none());

    let callback = NativeBinding {
        symbol: "bn_cb".to_owned(),
        parameters: vec![AbiType::Callback],
        declared_parameters: vec![String::new()],
        result: ResultConvention::VoidOrError,
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    assert!(dynamic_shape(&callback, &no_structs).is_some());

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
        dynamic_shape(&unsupported_arity, &no_structs).is_none(),
        "unsupported arity must fail at load_dynamic, not runtime"
    );
}

/// A `STRUCT` parameter of a shared-object member crosses as its fields, by
/// the layout its module declares; a struct with no layout, or fields past
/// the loader's call shapes, cannot be bound.
#[test]
fn dynamic_shape_spreads_a_struct_parameter_into_its_fields() {
    let describe = NativeBinding {
        symbol: "bn_probe_describe".to_owned(),
        parameters: vec![AbiType::Struct, AbiType::Int32],
        declared_parameters: vec!["Label".to_owned(), "INTEGER".to_owned()],
        result: ResultConvention::Value(AbiType::Int64),
        receiver: Receiver::Static,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    let layout = vec![FieldKind::String, FieldKind::Int64];
    let structs = StructLayouts::from([("Label".to_owned(), layout.clone())]);
    let shape = dynamic_shape(&describe, &structs).expect("a struct spreads into its fields");
    assert_eq!(
        shape.parameters,
        vec![Word::Struct(SHARED_OBJECT_STRUCT), Word::Int32]
    );
    assert_eq!(shape.spreads, vec![Some(layout), None]);
    assert_eq!(shape.result, ResultShape::Int64);

    assert!(dynamic_shape(&describe, &StructLayouts::new()).is_none());
    let wide = StructLayouts::from([("Label".to_owned(), vec![FieldKind::Int64; 9])]);
    assert!(dynamic_shape(&describe, &wide).is_none());
}

/// A member whose library agrees with its record, but whose shape `bni` does
/// not call, is refused by what is missing: the call in `bni`.
#[test]
fn an_unsupported_call_shape_is_not_a_descriptor_mismatch() {
    let member = NativeBinding {
        symbol: "bn_probe_mix".to_owned(),
        parameters: vec![AbiType::Float64, AbiType::String, AbiType::Float64],
        declared_parameters: vec![String::new(); 3],
        result: ResultConvention::ValueOrError(AbiType::Float64),
        receiver: Receiver::Instance,
        stops: Vec::new(),
        declared_result: String::new(),
    };
    assert!(dynamic_shape(&member, &StructLayouts::new()).is_none());
    let message = refusal::without_call("BNProbe.binding", &member).message;
    assert!(
        message.contains(
            "`bni` has no call for the shape of `bn_probe_mix`, \
             (self, f64, string, f64) -> f64|error; `bnc` compiles it"
        ),
        "{message}"
    );
}
