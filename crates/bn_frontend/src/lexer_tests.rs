// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::{lexer::lex, source::SourceFile, token::TokenKind};

#[test]
fn newlines_inside_parentheses_and_brackets_are_suppressed_preserving_spans() {
    let source = SourceFile::new(
        "multiline.bn",
        "LET m AS INTEGER[2][2] = [\n    // row 0\n    [1,\n     2],\n    /* row 1\n    */ [3, 4]\n]\nPRINT(\n    m[0][1]\n)\n",
    );
    let tokens = lex(&source).expect("lex multiline delimiters");
    let newline_lines: Vec<usize> = tokens
        .iter()
        .filter(|token| matches!(token.kind, TokenKind::Newline))
        .map(|token| token.span.start().line)
        .collect();
    assert_eq!(newline_lines, vec![7, 10]);
    let print_token = tokens
        .iter()
        .find(|token| matches!(token.kind, TokenKind::Keyword("PRINT")))
        .expect("PRINT token");
    assert_eq!(
        (
            print_token.span.start().line,
            print_token.span.start().column
        ),
        (8, 1)
    );
    let idx_token = tokens
        .iter()
        .find(|token| matches!(token.kind, TokenKind::Identifier(ref name) if name == "m"))
        .expect("m token");
    assert_eq!(
        (idx_token.span.start().line, idx_token.span.start().column),
        (1, 5)
    );
}

#[test]
fn lexical_ergonomics_accepts_separators_exponents_upper_radices_and_escapes() {
    let source = SourceFile::new(
        "ergonomics.bn",
        "1_000_000 0xFF_FF 0X0a_BC 0b1010_0101 0B11_00 3.14_15 1.5e-6 2E+3 1_000.5e-1_0 1e0 0x1e-1 \"a\\nb\\tc\\rd\\\"\\\\\"\n",
    );
    let tokens = lex(&source).expect("lex valid ergonomic literals");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Integer("1000000".into()),
            TokenKind::Integer("0xFFFF".into()),
            TokenKind::Integer("0x0aBC".into()),
            TokenKind::Integer("0b10100101".into()),
            TokenKind::Integer("0b1100".into()),
            TokenKind::Float("3.1415".into()),
            TokenKind::Float("1.5e-6".into()),
            TokenKind::Float("2E+3".into()),
            TokenKind::Float("1000.5e-10".into()),
            TokenKind::Float("1e0".into()),
            TokenKind::Integer("0x1e".into()),
            TokenKind::Symbol(crate::token::Symbol::Minus),
            TokenKind::Integer("1".into()),
            TokenKind::String("a\nb\tc\rd\"\\".into()),
            TokenKind::Newline,
            TokenKind::Eof,
        ]
    );
    for bad in [
        "1_", "1__0", "0b_1", "0b1_", "0B1__0", "0x_F", "0xF_", "0X", "0B", "1_.5", "1._5", "1.e5",
        ".5e2", "1e", "1e+", "1e-", "1e_5", "1e+_5", "1e5_", "1_e5", "1e2e3", "1.5e2.3", "\"\\q\"",
    ] {
        assert!(
            lex(&SourceFile::new("bad.bn", bad)).is_err(),
            "malformed literal `{bad}` must be rejected by lexer"
        );
    }
}
