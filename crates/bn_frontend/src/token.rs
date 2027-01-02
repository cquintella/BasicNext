// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::source::Span;

include!(concat!(env!("OUT_DIR"), "/reserved_words.rs"));

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenKind {
    Identifier(String),
    Integer(String),
    Float(String),
    String(String),
    Keyword(&'static str),
    Special(&'static str),
    Symbol(Symbol),
    Newline,
    Eof,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Symbol {
    Assign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Plus,
    Minus,
    Star,
    Power,
    Slash,
    Percent,
    PlusAssign,
    MinusAssign,
    Increment,
    Decrement,
    StarAssign,
    PowerAssign,
    SlashAssign,
    PercentAssign,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    Comma,
    Colon,
    Dot,
}

#[must_use]
pub(crate) fn is_reserved_word(text: &str) -> bool {
    reserved_word(text).is_some()
}

/// The reserved-word table entry spelled `text`, borrowed for the whole run:
/// a keyword token holds it and allocates nothing.
#[must_use]
pub(crate) fn reserved_word(text: &str) -> Option<&'static str> {
    RESERVED_WORDS
        .binary_search(&text)
        .ok()
        .map(|index| RESERVED_WORDS[index])
}

#[must_use]
pub(crate) fn special_float_literal(text: &str) -> Option<&'static str> {
    SPECIAL_FLOAT_LITERALS
        .binary_search(&text)
        .ok()
        .map(|index| SPECIAL_FLOAT_LITERALS[index])
}

#[must_use]
pub fn reserved_words() -> &'static [&'static str] {
    RESERVED_WORDS
}

#[must_use]
pub fn special_float_literals() -> &'static [&'static str] {
    SPECIAL_FLOAT_LITERALS
}

/// Whether the identifier `text` is a word of the language, so no declaration
/// takes it: a name that the language declares, or a reserved word in lowercase
/// (keywords.md, "Reserved words and letter case").
#[must_use]
pub(crate) fn is_language_word(text: &str) -> bool {
    if LANGUAGE_NAMES.contains(&text) {
        return true;
    }
    let upper = text.to_ascii_uppercase();
    !text.contains(|character: char| character.is_ascii_uppercase())
        && (is_reserved_word(&upper) || special_float_literal(&upper).is_some())
}

/// The names of the functions and types that the language declares itself.
#[must_use]
pub fn language_names() -> &'static [&'static str] {
    LANGUAGE_NAMES
}

#[cfg(test)]
#[path = "token_tests.rs"]
mod tests;
