use super::{BinaryOp, division_by_zero};

#[test]
fn division_by_zero_preserves_operator_fact() {
    let diagnostic = division_by_zero(BinaryOp::Percent, bn_source::Span::unknown());
    let spec = diagnostic
        .structured
        .expect("division-by-zero must use the structured catalog");
    assert_eq!(spec.id.code(), "DIVISION_BY_ZERO");
    assert_eq!(spec.args[0].0, "operation");
    // The source spelling, not the IR operator name.
    assert_eq!(spec.args[0].1.to_string(), "%");
}

#[test]
fn index_error_preserves_bound_and_context_facts() {
    let diagnostic = super::super::index_out_of_bounds(4, 3, "vector", bn_source::Span::unknown());
    let spec = diagnostic
        .structured
        .expect("index error must use the structured catalog");
    assert_eq!(spec.id.code(), "INDEX_OUT_OF_BOUNDS");
    assert_eq!(spec.args[0].1.to_string(), "4");
    assert_eq!(spec.args[1].1.to_string(), "3");
    assert_eq!(spec.args[2].1.to_string(), "vector");
}

#[test]
fn string_concat_allocation_failure_reports_allocation_too_large() {
    let span = bn_source::Span::unknown();
    let failed = super::concatenate_strings_with("left", "right", span, |_, _| false)
        .expect_err("failed reservation");
    let spec = failed
        .structured
        .expect("allocation failure must use the structured catalog");
    assert_eq!(spec.id.code(), "ALLOCATION_TOO_LARGE");

    for (left, right, expected) in [
        ("left", "right", "leftright"),
        ("caf\u{e9}", "\u{1f600}", "caf\u{e9}\u{1f600}"),
        ("", "only", "only"),
    ] {
        let joined =
            super::concatenate_strings(left, right, span).expect("successful concatenation");
        assert!(matches!(joined, crate::Value::String(text) if &*text == expected));
    }
}
