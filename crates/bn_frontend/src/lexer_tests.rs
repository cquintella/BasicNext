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
