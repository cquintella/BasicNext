use super::{RESERVED_WORDS, is_reserved_word, special_float_literal};

#[test]
fn generated_reserved_words_are_exact_and_case_sensitive() {
    for word in RESERVED_WORDS {
        assert!(is_reserved_word(word));
        assert!(!is_reserved_word(&word.to_ascii_lowercase()));
    }
    assert!(!is_reserved_word("INF"));
    assert!(!is_reserved_word("NAN"));
    assert!(!is_reserved_word("Error"));
    assert_eq!(special_float_literal("NAN"), Some("NAN"));
    assert_eq!(special_float_literal("INF"), Some("INF"));
    assert_eq!(special_float_literal("nan"), None);
}
