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

/// Ceiling of a token on a 64-bit target: its kind and its span. Lower it
/// when a token shrinks; never raise it.
const TOKEN_BYTES: usize = 72;

#[test]
fn a_token_stays_within_its_footprint() {
    if cfg!(target_pointer_width = "64") {
        let size = std::mem::size_of::<super::Token>();
        assert!(size <= TOKEN_BYTES, "Token is {size} bytes");
    }
}

/// A keyword token holds a `&'static str` from the reserved-word table, not
/// an owned string: lexing one allocates nothing.
#[test]
fn a_keyword_token_borrows_the_reserved_word_table() {
    for entry in RESERVED_WORDS {
        let Some(word) = super::reserved_word(entry) else {
            panic!("{entry} is reserved");
        };
        let super::TokenKind::Keyword(held) = super::TokenKind::Keyword(word) else {
            panic!("a keyword token");
        };
        let held: &'static str = held;
        assert_eq!(held, *entry, "the token holds the table word");
    }
}
