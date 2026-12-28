use super::failure;

const DECLARED: &str = "NUMERIC_OVERFLOW+VECTOR_LENGTH_MISMATCH";

#[test]
fn a_declared_stop_records_its_own_id() {
    let recorded = failure("BNAbiShapes.Dot", DECLARED, "VECTOR_LENGTH_MISMATCH", None);
    assert_eq!(recorded.code, "VECTOR_LENGTH_MISMATCH");
    assert!(recorded.facts.is_empty(), "the site holds the whole text");
}

#[test]
fn an_undeclared_or_unnamed_stop_is_a_broken_contract() {
    for reported in [
        "INDEX_OUT_OF_BOUNDS",
        "",
        "NUMERIC_OVERFLOW+VECTOR_LENGTH_MISMATCH",
    ] {
        let recorded = failure("BNAbiShapes.Scale", DECLARED, reported, None);
        assert_eq!(recorded.code, "LIBRARY_CONTRACT_BROKEN", "{reported:?}");
        let (name, detail) = &recorded.facts[0];
        assert_eq!(*name, "detail");
        assert!(detail.contains("BNAbiShapes.Scale"), "{detail}");
    }
}
