use super::*;

#[test]
fn every_declarable_id_fills_its_schema_and_names_the_member() {
    for id in [
        DiagId::NUMERIC_OVERFLOW,
        DiagId::INDEX_OUT_OF_BOUNDS,
        DiagId::VECTOR_LENGTH_MISMATCH,
        DiagId::FORMAT_OUT_OF_RANGE,
        DiagId::ALLOCATION_TOO_LARGE,
    ] {
        let facts = facts(id, "BNAbiShapes.Dot").expect("declarable");
        let args = facts
            .iter()
            .map(|(name, value)| {
                (
                    (*name).to_owned(),
                    crate::DiagnosticValue::Text(value.clone()),
                )
            })
            .collect();
        let position = bn_source::Position {
            source_id: bn_source::SourceId(1),
            revision: bn_source::Revision(1),
            offset: 0,
            line: 1,
            column: 1,
        };
        let label = crate::Label {
            span: bn_source::Span {
                start: position,
                end: position,
            },
            style: crate::LabelStyle::Primary,
            text: None,
        };
        crate::Diagnostic::structured(id, args, vec![label]).expect("the schema is filled");
        assert!(
            facts
                .iter()
                .any(|(_, value)| value.contains("BNAbiShapes.Dot")),
            "{id:?} names the member"
        );
        assert!(is_declarable(id));
    }
}

#[test]
fn a_typed_member_is_named_by_its_public_form() {
    assert_eq!(member_name("BNAbiShapes", "ABS_INT64"), "BNAbiShapes.ABS");
    assert_eq!(member_name("BNAbiShapes", "Dot"), "BNAbiShapes.Dot");
}

#[test]
fn an_id_no_host_can_fill_is_not_declarable() {
    assert!(!is_declarable(DiagId::DIVISION_BY_ZERO));
    assert!(!is_declarable(DiagId::LIBRARY_CONTRACT_BROKEN));
}

#[test]
fn a_broken_contract_names_the_member_and_what_it_reported() {
    let detail = undeclared("BNAbiShapes.ABS", "INDEX_OUT_OF_BOUNDS");
    assert!(detail.contains("BNAbiShapes.ABS") && detail.contains("INDEX_OUT_OF_BOUNDS"));
    assert!(unnamed("BNAbiShapes.ABS").contains("BNAbiShapes.ABS"));
}
