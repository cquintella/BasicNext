use std::collections::BTreeMap;

use bn_ir::{FieldId, FieldLayout, FieldLayoutEntry, FieldRef, FieldSlot};
use bn_source::{Position, Revision, SourceId, Span};

use super::{Type, class_layout_fields, llvm_type};
use crate::ir::LlvmType;
use bn_types::{FloatType, IntegerType};

fn span() -> Span {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}

#[test]
fn class_layout_uses_validated_metadata_without_initializer_instructions() {
    let module = bn_ir::Module {
        field_names: vec!["first".into(), "second".into()],
        field_layouts: BTreeMap::from([(
            "Point".into(),
            FieldLayout {
                owner: "Point".into(),
                fields: vec![
                    FieldLayoutEntry {
                        id: FieldId::from_raw(0),
                        slot: FieldSlot::from_raw(0),
                        ty: Type::Integer(bn_types::IntegerType::Int32),
                        declaring_owner: "Point".into(),
                        weak: false,
                        span: span(),
                    },
                    FieldLayoutEntry {
                        id: FieldId::from_raw(1),
                        slot: FieldSlot::from_raw(1),
                        ty: Type::Boolean,
                        declaring_owner: "Point".into(),
                        weak: false,
                        span: span(),
                    },
                ],
                span: span(),
            },
        )]),
        ..bn_ir::Module::default()
    };

    let fields = class_layout_fields(&module, "Point");
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].reference.slot.value(), 0);
    assert_eq!(fields[0].ty, Type::Integer(bn_types::IntegerType::Int32));
    assert_eq!(fields[1].reference.slot.value(), 1);
    assert_eq!(fields[1].ty, Type::Boolean);
}

#[test]
fn qualified_layout_lookup_never_falls_back_to_a_last_segment() {
    let layout = |owner: &str, id: u32, ty: Type| FieldLayout {
        owner: owner.into(),
        fields: vec![FieldLayoutEntry {
            id: FieldId::from_raw(id),
            slot: FieldSlot::from_raw(0),
            ty,
            declaring_owner: owner.into(),
            weak: false,
            span: span(),
        }],
        span: span(),
    };
    let module = bn_ir::Module {
        field_names: vec!["left".into(), "right".into()],
        field_layouts: BTreeMap::from([
            (
                "#0.Point".into(),
                layout("#0.Point", 0, Type::Integer(bn_types::IntegerType::Int32)),
            ),
            ("#1.Point".into(), layout("#1.Point", 1, Type::Boolean)),
        ]),
        ..bn_ir::Module::default()
    };

    assert!(class_layout_fields(&module, "Point").is_empty());
    assert_eq!(
        class_layout_fields(&module, "#0.Point")[0]
            .reference
            .id
            .value(),
        0
    );
    assert_eq!(
        class_layout_fields(&module, "#1.Point")[0]
            .reference
            .id
            .value(),
        1
    );
    assert!(
        super::field_byte_offset(
            &module,
            &FieldRef {
                owner: "#0.Point".into(),
                id: FieldId::from_raw(1),
                slot: FieldSlot::from_raw(0),
            }
        )
        .is_none()
    );
}

#[test]
fn llvm_type_uses_contract_integer_widths() {
    assert_eq!(
        llvm_type(&Type::Integer(IntegerType::Int32)),
        Some(LlvmType::I32)
    );
    assert_eq!(
        llvm_type(&Type::Integer(IntegerType::Byte)),
        Some(LlvmType::I8)
    );
    assert_eq!(
        llvm_type(&Type::Integer(IntegerType::UInt64)),
        Some(LlvmType::I64)
    );
}

#[test]
fn llvm_type_uses_contract_float_widths() {
    assert_eq!(
        llvm_type(&Type::Float(FloatType::Float32)),
        Some(LlvmType::Float)
    );
    assert_eq!(
        llvm_type(&Type::Float(FloatType::Float64)),
        Some(LlvmType::Double)
    );
}

#[test]
fn string_payload_skips_the_header() {
    assert_eq!(
        super::string_payload(".bn_eof").to_string(),
        "getelementptr inbounds (i8, ptr @.bn_eof, i64 16)"
    );
}
