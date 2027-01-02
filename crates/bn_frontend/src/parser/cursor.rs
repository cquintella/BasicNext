//! The token cursor: lookahead, expectations, line slices and errors.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::semantic::duplicate_name;
use crate::token::is_language_word;

/// The name that a declaration gives, with its place. Every declaration of a
/// program reads its name here, and only here: a word that the language already
/// uses cannot be declared again (0.7.md, "Scopes and bindings").
///
/// `AS` stands where a name is missing, so it is the syntax error `expected`.
pub(crate) fn declared_name(token: &Token, expected: &str) -> Result<(String, Span), Diagnostic> {
    match &token.kind {
        TokenKind::Identifier(name) if is_language_word(name) => {
            Err(duplicate_name(name.as_str(), token.span))
        }
        TokenKind::Identifier(name) => Ok((name.clone(), token.span)),
        TokenKind::Keyword(word) | TokenKind::Special(word) if *word != "AS" => {
            Err(duplicate_name(*word, token.span))
        }
        _ => Err(Parser::error_at(expected, token.span)),
    }
}

impl<'a> Parser<'a> {
    /// Reads the name of a declaration at the cursor.
    pub(crate) fn declaration_name(&mut self) -> Result<String, Diagnostic> {
        let (name, _) = declared_name(
            self.peek(),
            bn_catalog::text("frontend", "msg.expected_identifier"),
        )?;
        self.take();
        Ok(name)
    }
    pub(crate) fn line_tokens(&self) -> &'a [Token] {
        let end = self.tokens[self.index..]
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Newline | TokenKind::Eof))
            .unwrap_or(0);
        &self.tokens[self.index..self.index + end]
    }

    pub(crate) fn consume_to_newline(&mut self) -> Result<(), Diagnostic> {
        while !self.newline_token() && !self.eof() {
            self.take();
        }
        self.newline().map(|_| ())
    }
    pub(crate) fn newline(&mut self) -> Result<crate::source::Position, Diagnostic> {
        if self.newline_token() {
            Ok(self.take().span.end())
        } else {
            Err(self.error("expected end of line"))
        }
    }
    pub(crate) fn newlines(&mut self) {
        while self.newline_token() {
            self.take();
        }
    }
    pub(crate) fn identifier_name(&mut self) -> Result<String, Diagnostic> {
        match &self.peek().kind {
            TokenKind::Identifier(name) => {
                let name = name.clone();
                self.take();
                Ok(name)
            }
            _ => Err(self.error("expected identifier")),
        }
    }
    pub(crate) fn expect_keyword(&mut self, word: &str) -> Result<(), Diagnostic> {
        if self.keyword(word) {
            self.take();
            Ok(())
        } else {
            Err(Diagnostic::parse_error(
                word,
                bn_catalog::text("frontend", "msg.current_declaration_or_statement"),
                self.peek().span,
            ))
        }
    }
    pub(crate) fn expect_symbol(&mut self, symbol: Symbol) -> Result<(), Diagnostic> {
        if self.symbol(symbol) {
            self.take();
            Ok(())
        } else {
            Err(self.error("expected punctuation"))
        }
    }
    pub(crate) fn keyword(&self, word: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Keyword(value) if *value == word)
    }
    pub(crate) fn symbol(&self, symbol: Symbol) -> bool {
        matches!(self.peek().kind, TokenKind::Symbol(value) if value == symbol)
    }
    pub(crate) fn newline_token(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Newline)
    }
    pub(crate) fn eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }
    pub(crate) fn peek(&self) -> &'a Token {
        if self.index < self.tokens.len() {
            &self.tokens[self.index]
        } else {
            self.tokens.last().expect("token stream is not empty")
        }
    }
    pub(crate) fn take(&mut self) -> &'a Token {
        let token = self.peek();
        self.index += 1;
        token
    }
    pub(crate) fn previous(&self) -> &'a Token {
        &self.tokens[self.index - 1]
    }
    /// Parses an expression slice taken from the current line; an empty slice
    /// (e.g. `LET x AS INTEGER =`) is a syntax error at the cursor, never a panic.
    pub(crate) fn expression_in(&self, tokens: &[Token]) -> Result<Expression, Diagnostic> {
        if tokens.is_empty() {
            return Err(self.error("expected expression"));
        }
        parse_expression_at(tokens, self.depth)
    }

    pub(crate) fn error(&self, message: impl Into<String>) -> Diagnostic {
        Self::error_at(message, self.peek().span)
    }

    pub(crate) fn error_at(message: impl Into<String>, span: Span) -> Diagnostic {
        let message = message.into();
        Diagnostic::parse_message(&message, span).unwrap_or_else(|_| Diagnostic {
            code: "E0100",
            message: "parser error".into(),
            span,
            structured: None,
        })
    }
}
