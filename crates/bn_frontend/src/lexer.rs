// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::{
    diagnostic::Diagnostic,
    source::{Position, SourceFile, Span},
    token::{Symbol, Token, TokenKind, reserved_word, special_float_literal},
};

/// Lexes a source file into tokens.
///
/// # Errors
///
/// Returns a diagnostic when the source violates a lexical rule.
pub fn lex(source: &SourceFile) -> Result<Vec<Token>, Diagnostic> {
    lex_for_submission(source).map_err(|failure| match failure {
        LexFailure::Invalid(diagnostic) | LexFailure::OpenAtEof { diagnostic, .. } => diagnostic,
    })
}

pub(crate) enum OpenLexicalConstruct {
    String,
    BlockComment,
}

pub(crate) enum LexFailure {
    Invalid(Diagnostic),
    OpenAtEof {
        diagnostic: Diagnostic,
        construct: OpenLexicalConstruct,
    },
}

impl From<Diagnostic> for LexFailure {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Invalid(diagnostic)
    }
}

pub(crate) fn lex_for_submission(source: &SourceFile) -> Result<Vec<Token>, LexFailure> {
    Lexer::new(source).run()
}

struct Lexer<'a> {
    source: &'a SourceFile,
    offset: usize,
    line: usize,
    column: usize,
    nesting_depth: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a SourceFile) -> Self {
        Self {
            source,
            offset: 0,
            line: 1,
            column: 1,
            nesting_depth: 0,
            tokens: Vec::new(),
        }
    }

    fn run(mut self) -> Result<Vec<Token>, LexFailure> {
        while let Some(character) = self.peek() {
            match character {
                ' ' | '\t' => {
                    self.advance();
                }
                '\n' => self.newline(),
                '\r' if self.peek_next() == Some('\n') => {
                    self.advance();
                    self.newline();
                }
                '\r' => return Err(self.error("bare carriage return; use LF or CRLF").into()),
                '/' if self.starts("//") => self.line_comment(),
                '/' if self.starts("/*") => self.block_comment()?,
                '"' => self.string()?,
                '0'..='9' => self.number()?,
                '.' if self.peek_next().is_some_and(|value| value.is_ascii_digit()) => {
                    return Err(self.error("a number cannot start with '.'").into());
                }
                value if is_identifier_start(value) => self.identifier(),
                _ => self.symbol()?,
            }
        }
        if !matches!(
            self.tokens.last().map(|token| &token.kind),
            Some(TokenKind::Newline) | None
        ) {
            self.push(TokenKind::Newline, self.position());
        }
        self.push(TokenKind::Eof, self.position());
        Ok(self.tokens)
    }

    fn position(&self) -> Position {
        Position {
            source_id: self.source.source_id,
            revision: self.source.revision,
            offset: self.offset,
            line: self.line,
            column: self.column,
        }
    }
    fn span(&self, start: Position) -> Span {
        Span::new(start, self.position())
    }
    fn error(&self, message: impl Into<String>) -> Diagnostic {
        self.error_at(self.position(), message)
    }
    fn error_at(&self, start: Position, message: impl Into<String>) -> Diagnostic {
        Diagnostic::lexical_error(message, "valid BN character sequence", self.span(start))
    }
    fn peek(&self) -> Option<char> {
        self.source.text[self.offset..].chars().next()
    }
    fn peek_next(&self) -> Option<char> {
        self.source.text[self.offset..].chars().nth(1)
    }
    fn starts(&self, text: &str) -> bool {
        self.source.text[self.offset..].starts_with(text)
    }
    fn advance(&mut self) -> Option<char> {
        let value = self.peek()?;
        self.offset += value.len_utf8();
        self.column += 1;
        Some(value)
    }
    fn push(&mut self, kind: TokenKind, start: Position) {
        self.tokens.push(Token {
            kind,
            span: self.span(start),
        });
    }
    fn newline(&mut self) {
        let start = self.position();
        self.advance();
        if self.nesting_depth == 0 {
            self.push(TokenKind::Newline, start);
        }
        self.line += 1;
        self.column = 1;
    }

    fn line_comment(&mut self) {
        while self
            .peek()
            .is_some_and(|value| value != '\n' && value != '\r')
        {
            self.advance();
        }
    }
    fn block_comment(&mut self) -> Result<(), LexFailure> {
        let start = self.position();
        self.advance();
        self.advance();
        while !self.starts("*/") {
            match self.peek() {
                None => {
                    return Err(LexFailure::OpenAtEof {
                        diagnostic: Diagnostic::lexical(
                            bn_catalog::text("frontend", "msg.session_unterminated_block_comment"),
                            self.span(start),
                        ),
                        construct: OpenLexicalConstruct::BlockComment,
                    });
                }
                Some('/') if self.starts("/*") => {
                    return Err(self.error("nested block comments are not allowed").into());
                }
                Some('\n') => self.newline(),
                Some('\r') if self.peek_next() == Some('\n') => {
                    self.advance();
                    self.newline();
                }
                Some('\r') => {
                    return Err(self.error("bare carriage return; use LF or CRLF").into());
                }
                Some(_) => {
                    self.advance();
                }
            }
        }
        self.advance();
        self.advance();
        Ok(())
    }
    fn string(&mut self) -> Result<(), LexFailure> {
        let start = self.position();
        self.advance();
        let mut value = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(LexFailure::OpenAtEof {
                        diagnostic: Diagnostic::lexical(
                            bn_catalog::text("frontend", "msg.session_unterminated_string_literal"),
                            self.span(start),
                        ),
                        construct: OpenLexicalConstruct::String,
                    });
                }
                Some('\n' | '\r') => {
                    return Err(Diagnostic::lexical(
                        "string literals cannot contain a line break",
                        self.span(start),
                    )
                    .into());
                }
                Some('"') => {
                    self.advance();
                    self.push(TokenKind::String(value), start);
                    return Ok(());
                }
                Some('\\') => {
                    let start = self.position();
                    self.advance();
                    match self.advance() {
                        Some('"') => value.push('"'),
                        Some('\\') => value.push('\\'),
                        Some('n') => value.push('\n'),
                        Some('t') => value.push('\t'),
                        Some('r') => value.push('\r'),
                        _ => {
                            return Err(self
                                .error_at(
                                    start,
                                    bn_catalog::text("frontend", "lexer.escape.unsupported"),
                                )
                                .into());
                        }
                    }
                }
                Some(character) if character.is_control() || character == '\u{7f}' => {
                    return Err(Diagnostic::lexical(
                        "string literals cannot contain control characters",
                        self.span(start),
                    )
                    .into());
                }
                Some(character) => {
                    value.push(character);
                    self.advance();
                }
            }
        }
    }
    fn number(&mut self) -> Result<(), Diagnostic> {
        let start = self.position();
        let is_prefixed_radix =
            self.starts("0x") || self.starts("0X") || self.starts("0b") || self.starts("0B");
        let mut previous = None;
        while let Some(character) = self.peek() {
            if character.is_ascii_alphanumeric()
                || character == '_'
                || character == '.'
                || (!is_prefixed_radix
                    && matches!(character, '+' | '-')
                    && matches!(previous, Some('e' | 'E')))
            {
                previous = self.advance();
            } else {
                break;
            }
        }
        let text = &self.source.text[start.offset..self.offset];
        let parsed = parse_numeric_token(text).ok_or_else(|| {
            Diagnostic::lexical(
                format!("malformed numeric literal '{text}'"),
                self.span(start),
            )
        })?;
        self.push(parsed, start);
        Ok(())
    }
    fn identifier(&mut self) {
        let start = self.position();
        while self.peek().is_some_and(is_identifier_continue) {
            self.advance();
        }
        let text = &self.source.text[start.offset..self.offset];
        let kind = if let Some(literal) = special_float_literal(text) {
            TokenKind::Special(literal)
        } else if let Some(word) = reserved_word(text) {
            TokenKind::Keyword(word)
        } else {
            TokenKind::Identifier(text.into())
        };
        self.push(kind, start);
    }
    fn symbol(&mut self) -> Result<(), Diagnostic> {
        let start = self.position();
        let (symbol, width) = if self.starts("**=") {
            (Symbol::PowerAssign, 3)
        } else if self.starts("**") {
            (Symbol::Power, 2)
        } else if self.starts("+=") {
            (Symbol::PlusAssign, 2)
        } else if self.starts("-=") {
            (Symbol::MinusAssign, 2)
        } else if self.starts("++") {
            (Symbol::Increment, 2)
        } else if self.starts("--") {
            (Symbol::Decrement, 2)
        } else if self.starts("*=") {
            (Symbol::StarAssign, 2)
        } else if self.starts("/=") {
            (Symbol::SlashAssign, 2)
        } else if self.starts("%=") {
            (Symbol::PercentAssign, 2)
        } else if self.starts("<=") {
            (Symbol::LessEqual, 2)
        } else if self.starts(">=") {
            (Symbol::GreaterEqual, 2)
        } else if self.starts("<>") {
            (Symbol::NotEqual, 2)
        } else {
            match self.peek() {
                Some('=') => (Symbol::Assign, 1),
                Some('+') => (Symbol::Plus, 1),
                Some('-') => (Symbol::Minus, 1),
                Some('*') => (Symbol::Star, 1),
                Some('/') => (Symbol::Slash, 1),
                Some('%') => (Symbol::Percent, 1),
                Some('<') => (Symbol::Less, 1),
                Some('>') => (Symbol::Greater, 1),
                Some('(') => (Symbol::LeftParen, 1),
                Some(')') => (Symbol::RightParen, 1),
                Some('[') => (Symbol::LeftBracket, 1),
                Some(']') => (Symbol::RightBracket, 1),
                Some(',') => (Symbol::Comma, 1),
                Some(':') => (Symbol::Colon, 1),
                Some('.') => (Symbol::Dot, 1),
                Some('^') => {
                    self.advance();
                    return Err(Diagnostic::lexical_error(
                        "^",
                        "** for exponentiation",
                        self.span(start),
                    ));
                }
                Some(value) => {
                    self.advance();
                    return Err(Diagnostic::lexical_error(
                        value.to_string(),
                        "a Basic Next token",
                        self.span(start),
                    ));
                }
                None => unreachable!(),
            }
        };
        for _ in 0..width {
            self.advance();
        }
        match symbol {
            Symbol::LeftParen | Symbol::LeftBracket => self.nesting_depth += 1,
            Symbol::RightParen | Symbol::RightBracket => {
                self.nesting_depth = self.nesting_depth.saturating_sub(1);
            }
            _ => {}
        }
        self.push(TokenKind::Symbol(symbol), start);
        Ok(())
    }
}

fn is_identifier_start(value: char) -> bool {
    value.is_ascii_alphabetic() || value == '_'
}
fn is_identifier_continue(value: char) -> bool {
    is_identifier_start(value) || value.is_ascii_digit()
}
fn is_separated_digits(text: &str, is_digit: impl Fn(char) -> bool) -> bool {
    if text.is_empty() || text.starts_with('_') || text.ends_with('_') {
        return false;
    }
    let mut previous_underscore = false;
    for ch in text.chars() {
        if ch == '_' {
            if previous_underscore {
                return false;
            }
            previous_underscore = true;
        } else if is_digit(ch) {
            previous_underscore = false;
        } else {
            return false;
        }
    }
    true
}

fn strip_underscores(text: &str) -> String {
    text.chars().filter(|&ch| ch != '_').collect()
}

fn parse_numeric_token(text: &str) -> Option<TokenKind> {
    if let Some(digits) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        return is_separated_digits(digits, |ch| matches!(ch, '0' | '1'))
            .then(|| TokenKind::Integer(format!("0b{}", strip_underscores(digits))));
    }
    if let Some(digits) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return is_separated_digits(digits, |ch| ch.is_ascii_hexdigit())
            .then(|| TokenKind::Integer(format!("0x{}", strip_underscores(digits))));
    }
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(pos) => (&text[..pos], Some(&text[pos + 1..])),
        None => (text, None),
    };
    let has_dot = if let Some((int_part, frac_part)) = mantissa.split_once('.') {
        if !is_separated_digits(int_part, |ch| ch.is_ascii_digit())
            || !is_separated_digits(frac_part, |ch| ch.is_ascii_digit())
        {
            return None;
        }
        true
    } else {
        if !is_separated_digits(mantissa, |ch| ch.is_ascii_digit()) {
            return None;
        }
        false
    };
    if let Some(exp) = exponent {
        let exp_digits = exp
            .strip_prefix('+')
            .or_else(|| exp.strip_prefix('-'))
            .unwrap_or(exp);
        if !is_separated_digits(exp_digits, |ch| ch.is_ascii_digit()) {
            return None;
        }
    }
    let normalized = strip_underscores(text);
    Some(if has_dot || exponent.is_some() {
        TokenKind::Float(normalized)
    } else {
        TokenKind::Integer(normalized)
    })
}

#[cfg(test)]
#[path = "lexer_tests.rs"]
mod tests;
