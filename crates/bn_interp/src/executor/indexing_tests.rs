use super::checked_index;

#[test]
fn switching_text_does_not_reuse_a_previous_byte_offset() {
    let span = bn_source::Span::unknown();
    let cache = std::cell::RefCell::new(crate::TextPositions::new());
    let wide = bn_value::shared_string("😀xyz");
    let narrow = bn_value::shared_string("abcdefg");
    for (source, index, expected) in [(&wide, 1, "x"), (&narrow, 2, "c"), (&wide, 2, "y")] {
        let value = super::string_character(&cache, source, index, span).expect("valid scalar");
        assert!(matches!(value, bn_value::Value::String(text) if &*text == expected));
    }
    assert!(
        cache
            .borrow_mut()
            .take(|owner| std::ptr::eq(owner.as_ptr(), std::sync::Arc::as_ptr(&narrow)))
            .is_some()
    );
}

/// An index outside `0..length` reports the index as written, negative
/// ones included, and the length (the native trap's facts).
#[test]
fn checked_index_reports_the_index_and_length() {
    let span = bn_source::Span::unknown();
    assert_eq!(checked_index(2, 3, "vector", span).ok(), Some(2));
    for (index, text) in [
        (3, "Index 3 is outside vector (bound: 3)."),
        (-1, "Index -1 is outside vector (bound: 3)."),
    ] {
        let diagnostic = checked_index(index, 3, "vector", span).expect_err("outside");
        let rendered = bn_diag::Catalog::embedded_global()
            .render(diagnostic.structured.as_ref().expect("structured"))
            .expect("renders");
        assert_eq!(rendered.message, text);
    }
}
