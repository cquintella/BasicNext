// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::{
    ast::{
        DeclarationKind, ExprId, Expression, ExpressionKind, Item, Literal, Program, TypeReference,
    },
    diagnostic::Diagnostic,
    source::Span,
    token::{Symbol, Token, TokenKind},
};

/// Parses the top-level structure and compound block terminators of a BN source file.
///
/// # Errors
///
/// Returns a diagnostic when declarations or block terminators are malformed.
pub fn parse(tokens: &[Token]) -> Result<Program, Diagnostic> {
    Parser {
        tokens,
        index: 0,
        source_name: None,
        depth: 0,
    }
    .program()
}

/// Parses tokens while preserving the originating source name in the syntax AST.
///
/// # Errors
///
/// Returns a diagnostic when the token sequence does not follow BN grammar.
pub fn parse_named(
    tokens: &[Token],
    source_name: impl Into<String>,
) -> Result<Program, Diagnostic> {
    Parser {
        tokens,
        index: 0,
        source_name: Some(source_name.into()),
        depth: 0,
    }
    .program()
}

/// Parses one expression token sequence, terminated by `NEWLINE` or `EOF`.
///
/// # Errors
///
/// Returns a diagnostic when the expression does not follow BN precedence rules.
pub fn parse_expression(tokens: &[Token]) -> Result<Expression, Diagnostic> {
    parse_expression_at(tokens, 0)
}

/// Parses one expression inside `depth` open blocks: the blocks count toward
/// the nesting limit together with the expression's own parentheses.
pub(crate) fn parse_expression_at(
    tokens: &[Token],
    depth: usize,
) -> Result<Expression, Diagnostic> {
    if tokens.is_empty() {
        // Callers with a position use `Parser::expression_in`; this backstop only
        // guarantees the public entry point never panics on an empty slice.
        let unknown = crate::source::Position {
            source_id: crate::source::SourceId::UNKNOWN,
            revision: crate::source::Revision::UNKNOWN,
            offset: 0,
            line: 1,
            column: 1,
        };
        return Err(Diagnostic::parse_error(
            "an expression",
            bn_catalog::text("frontend", "msg.current_declaration_or_statement"),
            Span::new(unknown, unknown),
        ));
    }
    let mut parser = ExpressionParser {
        tokens,
        index: 0,
        depth,
    };
    let expression = parser.expression(0)?;
    if !parser.at_end() && !matches!(parser.peek_kind(), TokenKind::Newline | TokenKind::Eof) {
        return Err(parser.error("unexpected token after expression"));
    }
    Ok(expression)
}

fn require_host_capability_name(name: &str) -> Result<(), &'static str> {
    if name
        .chars()
        .next()
        .is_some_and(|letter| letter.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err("host capability names after HOST. must start with a capital letter")
    }
}

#[path = "parser/expressions.rs"]
mod expressions;
use expressions::ExpressionParser;

/// Value of an integer literal's text: decimal, `0x` hexadecimal, or `0b`
/// binary, with an optional leading minus.
fn integer_literal_value(text: &str) -> Option<i128> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let magnitude = if let Some(digits) = digits.strip_prefix("0x") {
        i128::from_str_radix(digits, 16).ok()?
    } else if let Some(digits) = digits.strip_prefix("0b") {
        i128::from_str_radix(digits, 2).ok()?
    } else {
        digits.parse::<i128>().ok()?
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// `constant-literal` in `0.7.ebnf` (0.6.2 C1): a minus sign applied to one
/// integer or floating-point literal is itself a literal, so `-1` folds into
/// `Literal::Integer("-1")`. Negative integers are written in decimal
/// (`-0xFF` → `"-255"`) because every downstream integer parser strips a
/// `0x`/`0b` prefix only at the start of the text. Any other shape is
/// returned unchanged.
fn negative_literal(initializer: Expression) -> Expression {
    let ExpressionKind::Unary { operator, operand } = &initializer.kind else {
        return initializer;
    };
    // Unary operators carry the token text; `text()` spells symbols by `Debug`.
    if *operator != format!("{:?}", Symbol::Minus) {
        return initializer;
    }
    let literal = match &operand.kind {
        ExpressionKind::Literal(Literal::Integer(text)) => {
            let Some(value) = integer_literal_value(text) else {
                return initializer;
            };
            Literal::Integer((-value).to_string())
        }
        ExpressionKind::Literal(Literal::Float(text)) => Literal::Float(format!("-{text}")),
        _ => return initializer,
    };
    Expression {
        id: ExprId::fresh(),
        kind: ExpressionKind::Literal(literal),
        span: initializer.span,
    }
}

/// 0.6.2 C2: an integer literal (optionally negative) initializing a binding
/// declared as exactly one floating-point type denotes that value as a float,
/// so `LET f AS FLOAT = 0xFF` holds `255.0`. A value not exactly representable
/// in the declared type is left as an integer literal, which semantic analysis
/// rejects as `TYPE_MISMATCH`. Any other type or initializer is unchanged.
fn float_literal_initializer(type_ref: &TypeReference, initializer: Expression) -> Expression {
    let [atom] = type_ref.alternatives.as_slice() else {
        return initializer;
    };
    if !atom.dimensions.is_empty() || !atom.parts.is_empty() {
        return initializer;
    }
    let kind = match atom.name.as_str() {
        "FLOAT32" => crate::types::FloatType::Float32,
        "FLOAT" | "FLOAT64" => crate::types::FloatType::Float64,
        _ => return initializer,
    };
    let initializer = negative_literal(initializer);
    let ExpressionKind::Literal(Literal::Integer(text)) = &initializer.kind else {
        return initializer;
    };
    let Some(float_text) = crate::types::literals::integer_literal_as_float(text, kind) else {
        return initializer;
    };
    Expression {
        id: ExprId::fresh(),
        kind: ExpressionKind::Literal(Literal::Float(float_text)),
        span: initializer.span,
    }
}
fn text(token: &Token) -> String {
    match &token.kind {
        TokenKind::Keyword(value) => (*value).to_string(),
        TokenKind::Identifier(value) => value.clone(),
        TokenKind::Integer(value) | TokenKind::Float(value) | TokenKind::String(value) => {
            value.clone()
        }
        TokenKind::Special(value) => (*value).into(),
        TokenKind::Symbol(symbol) => format!("{symbol:?}"),
        _ => String::new(),
    }
}

fn expression_atom(token: &Token) -> ExpressionKind {
    match &token.kind {
        TokenKind::Identifier(name) => ExpressionKind::Name { name: name.clone() },
        TokenKind::Integer(value) => ExpressionKind::Literal(Literal::Integer(value.clone())),
        TokenKind::Float(value) => ExpressionKind::Literal(Literal::Float(value.clone())),
        TokenKind::String(value) => ExpressionKind::Literal(Literal::String(value.clone())),
        TokenKind::Special(value) => ExpressionKind::Literal(Literal::Special((*value).into())),
        TokenKind::Keyword(word) if *word == "TRUE" => {
            ExpressionKind::Literal(Literal::Boolean(true))
        }
        TokenKind::Keyword(word) if *word == "FALSE" => {
            ExpressionKind::Literal(Literal::Boolean(false))
        }
        TokenKind::Keyword(word) if *word == "NULL" => ExpressionKind::Literal(Literal::Null),
        TokenKind::Keyword(word) if *word == "NA" => ExpressionKind::Literal(Literal::NotAvailable),
        TokenKind::Keyword(word) if *word == "EOF" => ExpressionKind::Literal(Literal::EndOfFile),
        TokenKind::Keyword(word) if *word == "SELF" => ExpressionKind::Name {
            name: (*word).to_string(),
        },
        TokenKind::Keyword(word) if *word == "SUPER" => ExpressionKind::Super,
        TokenKind::Keyword(word) => ExpressionKind::Literal(Literal::TypeName((*word).to_string())),
        _ => ExpressionKind::Literal(Literal::String(text(token))),
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
    source_name: Option<String>,
    /// Blocks open around the current statement (`bn_limits::source`).
    depth: usize,
}

enum BlockTerm {
    End(crate::source::Position),
    Else,
    Until(Expression),
}

#[path = "parser/blocks.rs"]
mod blocks;
#[path = "parser/cursor.rs"]
mod cursor;
#[path = "parser/declarations.rs"]
mod declarations;
#[path = "parser/signatures.rs"]
mod signatures;
#[path = "parser/statements.rs"]
mod statements;
#[path = "parser/type_references.rs"]
mod type_references;

impl DeclarationKind {
    fn end_word(self) -> &'static str {
        match self {
            Self::Function => "FUNCTION",
            Self::Class => "CLASS",
            Self::Struct => "STRUCT",
            Self::Interface => "INTERFACE",
        }
    }
}

/// `NESTING_TOO_DEEP` at `span`: the source opens more nesting levels than
/// `bn_limits::source::NESTING_DEPTH`.
pub(crate) fn nesting_too_deep(span: Span) -> Diagnostic {
    let id = crate::diagnostic::DiagId::NESTING_TOO_DEEP;
    Diagnostic::structured(
        id,
        vec![(
            "limit".into(),
            bn_limits::source::NESTING_DEPTH.to_string().into(),
        )],
        vec![crate::diagnostic::Label {
            span,
            style: crate::diagnostic::LabelStyle::Primary,
            text: None,
        }],
    )
    .unwrap_or_else(|reason| Diagnostic {
        code: id.code(),
        message: reason.into(),
        span,
        structured: None,
    })
}
