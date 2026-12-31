// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interactive session infrastructure for the Basic Next frontend:
//! submission classification (`classify_submission`), token streaming for syntax
//! highlighting, and incremental symbol accumulation (`SessionAccumulator`)
//! compiling top-level statements and expressions into validated BN IR (W1–W5).

use bn_diag::Diagnostic;
use bn_source::{SourceFile, Span};

use crate::{
    lexer::{LexFailure, OpenLexicalConstruct, lex_for_submission},
    parser::{parse, parse_expression},
    token::{Symbol, Token, TokenKind, is_reserved_word, special_float_literal},
};

/// Category of token produced during session classification for syntax highlighting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClassifiedTokenKind {
    Keyword,
    Identifier,
    Number,
    String,
    Comment,
    Symbol,
    Operator,
    Special,
    Newline,
    Whitespace,
    Other,
}

/// Token with byte offset, line, column, and classified category for editors/REPLs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClassifiedToken {
    pub kind: ClassifiedTokenKind,
    pub text: String,
    pub offset: usize,
    pub length: usize,
    pub line: usize,
    pub column: usize,
}

/// Result of evaluating the completeness of a submission buffer in the REPL.
#[derive(Debug)]
pub enum SubmissionCompleteness {
    /// The submission is syntactically complete and ready for execution.
    Complete { tokens: Vec<ClassifiedToken> },
    /// The submission has open blocks or delimiters and expects further input.
    Incomplete {
        tokens: Vec<ClassifiedToken>,
        open_constructs: Vec<String>,
    },
    /// The submission contains an unrecoverable syntax or lexical error.
    Invalid {
        tokens: Vec<ClassifiedToken>,
        diagnostic: Diagnostic,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpenBlockKind {
    Function,
    Class,
    Struct,
    Interface,
    If,
    While,
    For,
    Repeat,
}

impl OpenBlockKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Function => "FUNCTION",
            Self::Class => "CLASS",
            Self::Struct => "STRUCT",
            Self::Interface => "INTERFACE",
            Self::If => "IF",
            Self::While => "WHILE",
            Self::For => "FOR",
            Self::Repeat => "REPEAT",
        }
    }
}

fn make_parse_error(message: impl Into<String>, span: Span) -> Diagnostic {
    let message = message.into();
    Diagnostic::parse_message(&message, span).unwrap_or_else(|_| Diagnostic::lexical(message, span))
}

/// Classifies a submission string to determine if it is complete, incomplete, or invalid.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn classify_submission(source: &str) -> SubmissionCompleteness {
    let classified = scan_classified_tokens(source);
    let source_file = SourceFile::new("repl.bn", source);
    let tokens = match lex_for_submission(&source_file) {
        Ok(tokens) => tokens,
        Err(LexFailure::OpenAtEof { construct, .. }) => {
            let construct = match construct {
                OpenLexicalConstruct::String => "string",
                OpenLexicalConstruct::BlockComment => "comment",
            };
            return SubmissionCompleteness::Incomplete {
                tokens: classified,
                open_constructs: vec![construct.to_string()],
            };
        }
        Err(LexFailure::Invalid(diagnostic)) => {
            return SubmissionCompleteness::Invalid {
                tokens: classified,
                diagnostic,
            };
        }
    };

    let meaningful: Vec<&Token> = tokens
        .iter()
        .filter(|token| !matches!(token.kind, TokenKind::Newline | TokenKind::Eof))
        .collect();

    if meaningful.is_empty() {
        return SubmissionCompleteness::Complete { tokens: classified };
    }

    // 1. Delimiter balance check: `(` and `[`
    let mut delimiter_stack = Vec::new();
    for token in &tokens {
        match &token.kind {
            TokenKind::Symbol(Symbol::LeftParen) => {
                delimiter_stack.push(("(".to_string(), token.span));
            }
            TokenKind::Symbol(Symbol::LeftBracket) => {
                delimiter_stack.push(("[".to_string(), token.span));
            }
            TokenKind::Symbol(Symbol::RightParen) => {
                if let Some((open, _)) = delimiter_stack.pop() {
                    if open != "(" {
                        return SubmissionCompleteness::Invalid {
                            tokens: classified,
                            diagnostic: make_parse_error(
                                bn_catalog::text("frontend", "msg.session_unmatched_closing_paren"),
                                token.span,
                            ),
                        };
                    }
                } else {
                    return SubmissionCompleteness::Invalid {
                        tokens: classified,
                        diagnostic: make_parse_error(
                            bn_catalog::text("frontend", "msg.session_unmatched_closing_paren"),
                            token.span,
                        ),
                    };
                }
            }
            TokenKind::Symbol(Symbol::RightBracket) => {
                if let Some((open, _)) = delimiter_stack.pop() {
                    if open != "[" {
                        return SubmissionCompleteness::Invalid {
                            tokens: classified,
                            diagnostic: make_parse_error(
                                bn_catalog::text(
                                    "frontend",
                                    "msg.session_unmatched_closing_bracket",
                                ),
                                token.span,
                            ),
                        };
                    }
                } else {
                    return SubmissionCompleteness::Invalid {
                        tokens: classified,
                        diagnostic: make_parse_error(
                            bn_catalog::text("frontend", "msg.session_unmatched_closing_bracket"),
                            token.span,
                        ),
                    };
                }
            }
            _ => {}
        }
    }

    // 2. Block structure check: FUNCTION, CLASS, STRUCT, INTERFACE, IF, WHILE, FOR, REPEAT
    let mut block_stack: Vec<(OpenBlockKind, Span)> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if let TokenKind::Keyword(word) = &token.kind {
            match *word {
                "FUNCTION" => {
                    let is_preceded_by_end_or_exit = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END" || *prev == "EXIT"
                        );
                    // `FUNCTION(...)` is a type, and an INTERFACE method has no
                    // body (0.7.ebnf): neither opens a block.
                    let is_type = matches!(
                        tokens.get(index + 1).map(|next| &next.kind),
                        Some(TokenKind::Symbol(Symbol::LeftParen))
                    );
                    let in_interface =
                        matches!(block_stack.last(), Some((OpenBlockKind::Interface, _)));
                    if !is_preceded_by_end_or_exit && !is_type && !in_interface {
                        block_stack.push((OpenBlockKind::Function, token.span));
                    }
                }
                "CLASS" => {
                    let is_end = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END"
                        );
                    if !is_end {
                        block_stack.push((OpenBlockKind::Class, token.span));
                    }
                }
                "STRUCT" => {
                    let is_end = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END"
                        );
                    if !is_end {
                        block_stack.push((OpenBlockKind::Struct, token.span));
                    }
                }
                "INTERFACE" => {
                    let is_end = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END"
                        );
                    if !is_end {
                        block_stack.push((OpenBlockKind::Interface, token.span));
                    }
                }
                "WHILE" => {
                    let is_end_or_exit = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END" || *prev == "EXIT" || *prev == "CONTINUE"
                        );
                    if !is_end_or_exit {
                        block_stack.push((OpenBlockKind::While, token.span));
                    }
                }
                "FOR" => {
                    let is_end_or_exit = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END" || *prev == "EXIT" || *prev == "CONTINUE"
                        );
                    if !is_end_or_exit {
                        block_stack.push((OpenBlockKind::For, token.span));
                    }
                }
                "REPEAT" => {
                    let is_end_or_exit = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END" || *prev == "EXIT" || *prev == "CONTINUE"
                        );
                    if !is_end_or_exit {
                        block_stack.push((OpenBlockKind::Repeat, token.span));
                    }
                }
                "IF" => {
                    let is_end = index > 0
                        && matches!(
                            &tokens[index - 1].kind,
                            TokenKind::Keyword(prev) if *prev == "END" || *prev == "ELSE"
                        );
                    if !is_end {
                        // Check if block IF vs single-line IF
                        let mut cursor = index + 1;
                        let mut is_block_if = false;
                        while cursor < tokens.len() {
                            match &tokens[cursor].kind {
                                TokenKind::Keyword(w) if *w == "THEN" => {
                                    let next_after_then = cursor + 1;
                                    if next_after_then >= tokens.len()
                                        || matches!(
                                            &tokens[next_after_then].kind,
                                            TokenKind::Newline | TokenKind::Eof
                                        )
                                    {
                                        is_block_if = true;
                                    }
                                    break;
                                }
                                TokenKind::Newline | TokenKind::Eof => break,
                                _ => cursor += 1,
                            }
                        }
                        if is_block_if {
                            block_stack.push((OpenBlockKind::If, token.span));
                        }
                    }
                }
                "END" => {
                    if index + 1 < tokens.len()
                        && let TokenKind::Keyword(next_word) = &tokens[index + 1].kind
                    {
                        let matched = match *next_word {
                            "FUNCTION" => Some(OpenBlockKind::Function),
                            "CLASS" => Some(OpenBlockKind::Class),
                            "STRUCT" => Some(OpenBlockKind::Struct),
                            "INTERFACE" => Some(OpenBlockKind::Interface),
                            "IF" => Some(OpenBlockKind::If),
                            "WHILE" => Some(OpenBlockKind::While),
                            "FOR" => Some(OpenBlockKind::For),
                            "REPEAT" => Some(OpenBlockKind::Repeat),
                            _ => None,
                        };
                        if let Some(expected_kind) = matched {
                            if let Some((top_kind, _)) = block_stack.pop() {
                                if top_kind != expected_kind {
                                    return SubmissionCompleteness::Invalid {
                                        tokens: classified,
                                        diagnostic: make_parse_error(
                                            bn_catalog::fill(
                                                "frontend",
                                                "msg.session_mismatched_block_terminator",
                                                &[
                                                    ("expected", &top_kind.name()),
                                                    ("found", &next_word),
                                                ],
                                            ),
                                            token.span,
                                        ),
                                    };
                                }
                                index += 2;
                                continue;
                            }
                            return SubmissionCompleteness::Invalid {
                                tokens: classified,
                                diagnostic: make_parse_error(
                                    bn_catalog::fill(
                                        "frontend",
                                        "msg.session_unexpected_end_block",
                                        &[("name", &next_word)],
                                    ),
                                    token.span,
                                ),
                            };
                        }
                    }
                }
                // In Basic Next, REPEAT statement is terminated by END REPEAT:
                // `REPEAT \n statements \n UNTIL expr \n END REPEAT`
                // So OpenBlockKind::Repeat remains on the stack until END REPEAT.
                _ => {}
            }
        }
        index += 1;
    }

    let mut open_reasons = Vec::new();
    for (open_delim, _) in delimiter_stack {
        open_reasons.push(format!("delimiter: {open_delim}"));
    }
    for (open_block, _) in block_stack {
        open_reasons.push(format!("block: {}", open_block.name()));
    }

    // 3. Trailing operator or connector check
    if let Some(last_token) = meaningful.last() {
        let is_trailing_continuation = match &last_token.kind {
            TokenKind::Symbol(symbol) => matches!(
                symbol,
                Symbol::Plus
                    | Symbol::Minus
                    | Symbol::Star
                    | Symbol::Slash
                    | Symbol::Percent
                    | Symbol::Power
                    | Symbol::Assign
                    | Symbol::PlusAssign
                    | Symbol::MinusAssign
                    | Symbol::StarAssign
                    | Symbol::SlashAssign
                    | Symbol::PercentAssign
                    | Symbol::PowerAssign
                    | Symbol::Equal
                    | Symbol::NotEqual
                    | Symbol::Less
                    | Symbol::LessEqual
                    | Symbol::Greater
                    | Symbol::GreaterEqual
                    | Symbol::Comma
            ),
            TokenKind::Keyword(word) => matches!(
                *word,
                "AND"
                    | "OR"
                    | "XOR"
                    | "AS"
                    | "TO"
                    | "STEP"
                    | "THEN"
                    | "ELSE"
                    | "DIV"
                    | "SHL"
                    | "SHR"
                    | "IS"
                    | "IN"
            ),
            _ => false,
        };
        if is_trailing_continuation {
            open_reasons.push("continuation".to_string());
        }
    }

    if !open_reasons.is_empty() {
        return SubmissionCompleteness::Incomplete {
            tokens: classified,
            open_constructs: open_reasons,
        };
    }

    // 4. Validate syntax
    if let Err(diagnostic) = validate_submission_syntax(&tokens) {
        return SubmissionCompleteness::Invalid {
            tokens: classified,
            diagnostic,
        };
    }

    SubmissionCompleteness::Complete { tokens: classified }
}

fn validate_submission_syntax(tokens: &[Token]) -> Result<(), Diagnostic> {
    if tokens.is_empty() {
        return Ok(());
    }
    if parse(tokens).is_ok() {
        return Ok(());
    }
    let trimmed = trim_newlines(tokens);
    if parse_expression(trimmed).is_ok() {
        return Ok(());
    }
    let sp = tokens[0].span;
    let end_sp = tokens.last().map_or(sp, |t| t.span);
    let mut wrapped = vec![
        Token {
            kind: TokenKind::Keyword("FUNCTION"),
            span: sp,
        },
        Token {
            kind: TokenKind::Identifier("Start".to_string()),
            span: sp,
        },
        Token {
            kind: TokenKind::Symbol(Symbol::LeftParen),
            span: sp,
        },
        Token {
            kind: TokenKind::Symbol(Symbol::RightParen),
            span: sp,
        },
        Token {
            kind: TokenKind::Keyword("AS"),
            span: sp,
        },
        Token {
            kind: TokenKind::Identifier("VOID".to_string()),
            span: sp,
        },
        Token {
            kind: TokenKind::Newline,
            span: sp,
        },
    ];
    wrapped.extend_from_slice(trim_newlines(tokens));
    wrapped.push(Token {
        kind: TokenKind::Newline,
        span: end_sp,
    });
    wrapped.push(Token {
        kind: TokenKind::Keyword("END"),
        span: end_sp,
    });
    wrapped.push(Token {
        kind: TokenKind::Keyword("FUNCTION"),
        span: end_sp,
    });
    wrapped.push(Token {
        kind: TokenKind::Newline,
        span: end_sp,
    });
    wrapped.push(Token {
        kind: TokenKind::Eof,
        span: end_sp,
    });

    parse(&wrapped).map(|_| ())
}

pub(crate) fn trim_newlines(tokens: &[Token]) -> &[Token] {
    let mut start = 0;
    while start < tokens.len() && matches!(tokens[start].kind, TokenKind::Newline) {
        start += 1;
    }
    let mut end = tokens.len();
    while end > start && matches!(tokens[end - 1].kind, TokenKind::Newline | TokenKind::Eof) {
        end -= 1;
    }
    &tokens[start..end]
}

/// Captures highlighting tokens, including comments and unclosed literals.
/// The shared lexer determines whether a token is valid.
fn scan_classified_tokens(source: &str) -> Vec<ClassifiedToken> {
    use ClassifiedTokenKind as Kind;

    let mut tokens = Vec::new();
    let mut offset = 0;
    let mut line = 1;
    let mut column = 1;

    while let Some(character) = source[offset..].chars().next() {
        let remaining = &source[offset..];
        let (kind, length) = match character {
            '\n' => (Kind::Newline, 1),
            value if value.is_whitespace() => (
                Kind::Whitespace,
                remaining
                    .find(|value: char| value == '\n' || !value.is_whitespace())
                    .unwrap_or(remaining.len()),
            ),
            '/' if remaining.starts_with("//") => (
                Kind::Comment,
                remaining.find(['\n', '\r']).unwrap_or(remaining.len()),
            ),
            '/' if remaining.starts_with("/*") => (
                Kind::Comment,
                remaining["/*".len()..]
                    .find("*/")
                    .map_or(remaining.len(), |end| end + "/*".len() + "*/".len()),
            ),
            '"' => (Kind::String, string_highlight_length(remaining)),
            '0'..='9' => {
                let prefixed = remaining.starts_with("0x")
                    || remaining.starts_with("0X")
                    || remaining.starts_with("0b")
                    || remaining.starts_with("0B");
                let bytes = remaining.as_bytes();
                let mut len = 0;
                while len < bytes.len() {
                    let b = bytes[len];
                    if b.is_ascii_alphanumeric()
                        || b == b'_'
                        || b == b'.'
                        || (!prefixed
                            && matches!(b, b'+' | b'-')
                            && len > 0
                            && matches!(bytes[len - 1], b'e' | b'E'))
                    {
                        len += 1;
                    } else {
                        break;
                    }
                }
                (Kind::Number, len)
            }
            value if value.is_ascii_alphabetic() || value == '_' => {
                let length = remaining
                    .bytes()
                    .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                    .count();
                let kind = match &remaining[..length] {
                    text if special_float_literal(text).is_some() => Kind::Special,
                    text if is_reserved_word(text) => Kind::Keyword,
                    _ => Kind::Identifier,
                };
                (kind, length)
            }
            '+' | '-' | '*' | '/' | '%' | '^' | '=' | '<' | '>' => {
                (Kind::Operator, operator_highlight_length(remaining))
            }
            '(' | ')' | '[' | ']' | ',' | '.' | ':' | ';' => (Kind::Symbol, 1),
            _ => (Kind::Other, character.len_utf8()),
        };
        let text = &remaining[..length];
        tokens.push(ClassifiedToken {
            kind,
            text: text.to_string(),
            offset,
            length,
            line,
            column,
        });
        offset += length;
        for character in text.chars() {
            if character == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
    }

    tokens
}

/// Longest compound operator at the start of `source`, mirroring the lexer's set.
fn operator_highlight_length(source: &str) -> usize {
    const COMPOUND: [&str; 12] = [
        "**=", "**", "+=", "-=", "++", "--", "*=", "/=", "%=", "<=", ">=", "<>",
    ];
    COMPOUND
        .iter()
        .find(|operator| source.starts_with(**operator))
        .map_or(1, |operator| operator.len())
}

fn string_highlight_length(source: &str) -> usize {
    let mut characters = source.char_indices().skip(1);
    while let Some((offset, character)) = characters.next() {
        match character {
            '"' => return offset + 1,
            '\\' => {
                characters.next();
            }
            _ => {}
        }
    }
    source.len()
}

#[path = "session_accumulator.rs"]
pub mod session_accumulator;
#[path = "session_locator.rs"]
pub mod session_locator;
pub use session_accumulator::*;

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
