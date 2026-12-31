//! Recursive-descent type reference parser faithful to `0.7.ebnf`.
#![allow(clippy::wildcard_imports)]
use super::*;

/// Grammar context in which a type reference appears (`0.7.ebnf`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TypeContext {
    /// `return-type = "VOID" [ "OR" alternative-tail ] | value-type`
    Return,
    /// `parameter-type = "VOID" "OR" alternative-tail | value-type | open-vector-type`
    Parameter,
    /// `local-value-type = function-type | "VOID" "OR" local-alternative-tail | local-data-type [ "OR" local-alternative-tail ]`
    Local,
    /// `value-type = function-type | data-type [ "OR" alternative-tail ]`
    Value,
    /// `base-class-type = named-type | "HOST" "." identifier`
    BaseClass,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stop {
    End,
    RightParen,
    CommaOrRightParen,
}

impl Parser<'_> {
    pub(crate) fn type_reference(
        &self,
        tokens: &[Token],
        context: TypeContext,
    ) -> Result<crate::ast::TypeReference, Diagnostic> {
        let end = top_level_assign_index(tokens).unwrap_or(tokens.len());
        let slice = &tokens[..end];
        let mut cursor = TypeParser {
            parser: Some(self),
            tokens: slice,
            index: 0,
            depth: self.depth,
            fallback_span: self.peek().span,
            allow_expression_dimensions: context == TypeContext::Local,
        };
        let result = cursor.parse_root(context)?;
        if cursor.index < cursor.tokens.len() {
            return Err(cursor.error_at_current("msg.unexpected_token_in_type"));
        }
        Ok(result)
    }
}

/// Validates and parses a parenthesized `(FUNCTION(...) AS ...)` type slice
/// inside an `IS` test (`0.7.ebnf` `grouped-function-type`), enforcing both
/// the full `function-type` grammar and `bn_limits::source::NESTING_DEPTH`.
pub(crate) fn parse_grouped_function_type_slice(
    tokens: &[Token],
    initial_depth: usize,
    fallback_span: Span,
) -> Result<crate::ast::TypeAtom, Diagnostic> {
    let mut cursor = TypeParser {
        parser: None,
        tokens,
        index: 0,
        depth: initial_depth,
        fallback_span,
        allow_expression_dimensions: false,
    };
    let atom = cursor.parse_grouped_function_type()?;
    if cursor.index < cursor.tokens.len() {
        return Err(cursor.error_at_current("msg.unexpected_token_in_type"));
    }
    Ok(atom)
}

/// Finds the top-level `=` starting a binding/field initializer, ignoring `=`
/// inside vector dimension expressions (`[...]`) or parentheses (`(...)`).
fn top_level_assign_index(tokens: &[Token]) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => depth += 1,
            TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => {
                depth = depth.saturating_sub(1);
            }
            TokenKind::Symbol(Symbol::Assign) if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

struct TypeParser<'a> {
    parser: Option<&'a Parser<'a>>,
    tokens: &'a [Token],
    index: usize,
    depth: usize,
    fallback_span: Span,
    allow_expression_dimensions: bool,
}

impl<'a> TypeParser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.index)
    }

    fn at_stop(&self, stop: Stop) -> bool {
        match self.peek().map(|token| &token.kind) {
            None => true,
            Some(TokenKind::Symbol(Symbol::RightParen)) => {
                matches!(stop, Stop::RightParen | Stop::CommaOrRightParen)
            }
            Some(TokenKind::Symbol(Symbol::Comma)) => matches!(stop, Stop::CommaOrRightParen),
            _ => false,
        }
    }

    fn is_host_keyword(&self) -> bool {
        let host = bn_types::HOST_CONFIG
            .split_once('.')
            .map_or(bn_types::HOST_CONFIG, |(prefix, _)| prefix);
        self.keyword(host)
    }

    fn keyword(&self, word: &str) -> bool {
        matches!(self.peek().map(|token| &token.kind), Some(TokenKind::Keyword(k)) if *k == word)
    }

    fn symbol(&self, symbol: Symbol) -> bool {
        matches!(self.peek().map(|token| &token.kind), Some(TokenKind::Symbol(s)) if *s == symbol)
    }

    fn take(&mut self) -> &'a Token {
        let token = &self.tokens[self.index];
        self.index += 1;
        token
    }

    fn error_at_current(&self, key: &str) -> Diagnostic {
        let span = self
            .peek()
            .or_else(|| self.tokens.last())
            .map_or(self.fallback_span, |token| token.span);
        syntax_error_at(bn_catalog::text("frontend", key), span)
    }

    fn enter_nesting(&mut self) -> Result<(), Diagnostic> {
        self.depth += 1;
        if self.depth > bn_limits::source::NESTING_DEPTH {
            let span = self
                .peek()
                .or_else(|| self.tokens.last())
                .map_or(self.fallback_span, |token| token.span);
            return Err(super::nesting_too_deep(span));
        }
        Ok(())
    }

    fn parse_root(
        &mut self,
        context: TypeContext,
    ) -> Result<crate::ast::TypeReference, Diagnostic> {
        if context == TypeContext::BaseClass {
            let atom = self.parse_base_class()?;
            let span = atom.span;
            return Ok(crate::ast::TypeReference {
                alternatives: vec![atom],
                span,
            });
        }
        let alternatives = self.parse_type_alternatives(context, Stop::End)?;
        let span = Span::new(
            alternatives
                .first()
                .expect("non-empty alternatives")
                .span
                .start(),
            alternatives
                .last()
                .expect("non-empty alternatives")
                .span
                .end(),
        );
        Ok(crate::ast::TypeReference { alternatives, span })
    }

    fn parse_base_class(&mut self) -> Result<crate::ast::TypeAtom, Diagnostic> {
        let start = self.index;
        if self.is_host_keyword() {
            let host = self.take();
            if !self.symbol(Symbol::Dot) {
                return Err(self.error_at_current("msg.qualified_type_member"));
            }
            self.take();
            self.expect_identifier("msg.qualified_type_member")?;
            let end_span = self.tokens[self.index - 1].span;
            return Ok(crate::ast::TypeAtom {
                name: text(host),
                parts: self.tokens[start + 1..self.index]
                    .iter()
                    .map(text)
                    .collect(),
                dimensions: Vec::new(),
                span: Span::new(host.span.start(), end_span.end()),
            });
        }
        let span = self.parse_named_type()?;
        let slice = &self.tokens[start..self.index];
        Ok(crate::ast::TypeAtom {
            name: text(&slice[0]),
            parts: slice[1..].iter().map(text).collect(),
            dimensions: Vec::new(),
            span,
        })
    }

    fn parse_type_alternatives(
        &mut self,
        context: TypeContext,
        stop: Stop,
    ) -> Result<Vec<crate::ast::TypeAtom>, Diagnostic> {
        self.enter_nesting()?;
        let result =
            crate::stack::guarded(|| self.parse_type_alternatives_unguarded(context, stop));
        self.depth = self.depth.saturating_sub(1);
        result
    }

    fn parse_type_alternatives_unguarded(
        &mut self,
        context: TypeContext,
        stop: Stop,
    ) -> Result<Vec<crate::ast::TypeAtom>, Diagnostic> {
        if self.at_stop(stop) {
            return Err(self.error_at_current("msg.type_expected"));
        }
        if self.keyword("OR") || self.symbol(Symbol::Comma) {
            return Err(self.error_at_current("msg.type_separator_needs_two_types"));
        }
        let mut alternatives = Vec::new();
        if self.keyword("FUNCTION") {
            alternatives.push(self.parse_function_type(stop)?);
            return Ok(alternatives);
        }
        if self.keyword("VOID") {
            let void_token = self.take();
            if self.symbol(Symbol::LeftBracket) {
                return Err(syntax_error_at(
                    bn_catalog::text("frontend", "msg.void_vector_element"),
                    void_token.span,
                ));
            }
            let has_or = self.keyword("OR");
            match context {
                TypeContext::Return => {}
                TypeContext::Parameter | TypeContext::Local if has_or => {}
                TypeContext::Parameter
                | TypeContext::Local
                | TypeContext::Value
                | TypeContext::BaseClass => {
                    return Err(syntax_error_at(
                        bn_catalog::text("frontend", "msg.void_not_allowed_here"),
                        void_token.span,
                    ));
                }
            }
            alternatives.push(crate::ast::TypeAtom {
                name: text(void_token),
                parts: Vec::new(),
                dimensions: Vec::new(),
                span: void_token.span,
            });
        } else if is_absence_token(self.peek()) {
            let token = self.take();
            if !self.keyword("OR") {
                return Err(syntax_error_at(
                    bn_catalog::text("frontend", "msg.type_expected"),
                    token.span,
                ));
            }
            alternatives.push(crate::ast::TypeAtom {
                name: text(token),
                parts: Vec::new(),
                dimensions: Vec::new(),
                span: token.span,
            });
        } else {
            alternatives.push(self.parse_data_type()?);
        }
        while self.keyword("OR") {
            self.take();
            if self.at_stop(stop) || self.keyword("OR") || self.symbol(Symbol::Comma) {
                return Err(self.error_at_current("msg.type_separator_needs_two_types"));
            }
            if self.keyword("FUNCTION") {
                alternatives.push(self.parse_function_type(stop)?);
                break;
            }
            if self.keyword("VOID") {
                return Err(self.error_at_current("msg.void_in_alternative_tail"));
            }
            if is_absence_token(self.peek()) {
                let token = self.take();
                alternatives.push(crate::ast::TypeAtom {
                    name: text(token),
                    parts: Vec::new(),
                    dimensions: Vec::new(),
                    span: token.span,
                });
            } else {
                alternatives.push(self.parse_data_type()?);
            }
        }
        Ok(alternatives)
    }

    fn parse_data_type(&mut self) -> Result<crate::ast::TypeAtom, Diagnostic> {
        if self.symbol(Symbol::LeftParen) {
            return self.parse_grouped_function_type();
        }
        if self.keyword("WEAK") {
            return self.parse_weak_named_type();
        }
        if self.keyword("POINTER") {
            return self.parse_pointer_type();
        }
        let start = self.index;
        let first_span = if is_scalar_token(self.peek()) {
            self.take().span
        } else if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Identifier(_))) {
            self.parse_named_type()?
        } else if self.is_host_keyword() {
            let host = self.take();
            if !self.symbol(Symbol::Dot) {
                return Err(self.error_at_current("msg.qualified_type_member"));
            }
            self.take();
            let member = self.expect_identifier("msg.qualified_type_member")?;
            Span::new(host.span.start(), member.span.end())
        } else {
            return Err(self.error_at_current("msg.type_expected"));
        };
        let mut dimensions = Vec::new();
        while self.symbol(Symbol::LeftBracket) {
            if let Some(dim) = self.parse_vector_dimension()? {
                dimensions.push(dim);
            }
        }
        let slice = &self.tokens[start..self.index];
        let end_span = slice.last().map_or(first_span, |t| t.span);
        Ok(crate::ast::TypeAtom {
            name: text(&slice[0]),
            parts: slice[1..].iter().map(text).collect(),
            dimensions,
            span: Span::new(first_span.start(), end_span.end()),
        })
    }

    fn parse_grouped_function_type(&mut self) -> Result<crate::ast::TypeAtom, Diagnostic> {
        let open = self.take();
        if !self.keyword("FUNCTION") {
            return Err(syntax_error_at(
                bn_catalog::text("frontend", "msg.expected_parenthesized_function_type"),
                open.span,
            ));
        }
        let mut atom = self.parse_function_type(Stop::RightParen)?;
        if !self.symbol(Symbol::RightParen) {
            return Err(self.error_at_current("msg.expected_parenthesized_function_type"));
        }
        let close = self.take();
        atom.span = Span::new(open.span.start(), close.span.end());
        Ok(atom)
    }

    fn parse_weak_named_type(&mut self) -> Result<crate::ast::TypeAtom, Diagnostic> {
        let start = self.index;
        let weak = self.take();
        let named_span = self.parse_named_type_with_key("msg.weak_requires_named_type")?;
        let slice = &self.tokens[start..self.index];
        Ok(crate::ast::TypeAtom {
            name: text(weak),
            parts: slice[1..].iter().map(text).collect(),
            dimensions: Vec::new(),
            span: Span::new(weak.span.start(), named_span.end()),
        })
    }

    fn parse_pointer_type(&mut self) -> Result<crate::ast::TypeAtom, Diagnostic> {
        let start = self.index;
        let pointer = self.take();
        if !self.keyword("TO") {
            return Err(self.error_at_current("msg.pointer_requires_to"));
        }
        self.take();
        if self.keyword("VOID") || is_scalar_token(self.peek()) {
            self.take();
        } else if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Identifier(_))) {
            self.parse_named_type()?;
        } else {
            return Err(self.error_at_current("msg.pointer_element_expected"));
        }
        if self.symbol(Symbol::LeftBracket) {
            self.take();
            if !self.symbol(Symbol::RightBracket) {
                if !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Integer(_))) {
                    return Err(self.error_at_current("msg.pointer_dimension_literal"));
                }
                let length = self.take();
                written_length(length, length.span)?;
                if !self.symbol(Symbol::RightBracket) {
                    return Err(self.error_at_current("msg.pointer_close_bracket"));
                }
            }
            self.take();
            if self.symbol(Symbol::LeftBracket) {
                return Err(self.error_at_current("msg.pointer_single_dimension"));
            }
        }
        let slice = &self.tokens[start..self.index];
        let end_span = slice.last().expect("non-empty pointer type").span;
        Ok(crate::ast::TypeAtom {
            name: text(pointer),
            parts: slice[1..].iter().map(text).collect(),
            dimensions: Vec::new(),
            span: Span::new(pointer.span.start(), end_span.end()),
        })
    }

    fn parse_function_type(&mut self, stop: Stop) -> Result<crate::ast::TypeAtom, Diagnostic> {
        let start = self.index;
        let fn_token = self.take();
        if !self.symbol(Symbol::LeftParen) {
            return Err(self.error_at_current("msg.function_type_open_paren"));
        }
        self.take();
        if !self.symbol(Symbol::RightParen) {
            loop {
                if self.symbol(Symbol::Comma) || self.symbol(Symbol::RightParen) {
                    return Err(self.error_at_current("msg.type_separator_needs_two_types"));
                }
                // Optional parameter name: `identifier "AS" parameter-type`.
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Identifier(_)))
                    && matches!(
                        self.tokens.get(self.index + 1).map(|t| &t.kind),
                        Some(TokenKind::Keyword("AS"))
                    )
                {
                    self.take();
                    self.take();
                }
                self.parse_type_alternatives(TypeContext::Parameter, Stop::CommaOrRightParen)?;
                if self.symbol(Symbol::Comma) {
                    self.take();
                    if self.symbol(Symbol::RightParen) || self.peek().is_none() {
                        return Err(self.error_at_current("msg.type_separator_needs_two_types"));
                    }
                    continue;
                }
                break;
            }
        }
        if !self.symbol(Symbol::RightParen) {
            return Err(self.error_at_current("msg.function_type_close_paren"));
        }
        self.take();
        if !self.keyword("AS") {
            return Err(self.error_at_current("msg.function_type_as"));
        }
        self.take();
        self.parse_type_alternatives(TypeContext::Return, stop)?;
        let slice = &self.tokens[start..self.index];
        let end_span = slice.last().expect("non-empty function type").span;
        Ok(crate::ast::TypeAtom {
            name: text(fn_token),
            parts: slice[1..].iter().map(text).collect(),
            dimensions: Vec::new(),
            span: Span::new(fn_token.span.start(), end_span.end()),
        })
    }

    fn parse_named_type(&mut self) -> Result<Span, Diagnostic> {
        self.parse_named_type_with_key("msg.type_expected")
    }

    fn parse_named_type_with_key(&mut self, first_key: &str) -> Result<Span, Diagnostic> {
        let first = self.expect_identifier(first_key)?;
        let mut end = first.span.end();
        while self.symbol(Symbol::Dot) {
            self.take();
            let segment = self.expect_identifier("msg.qualified_type_member")?;
            end = segment.span.end();
        }
        Ok(Span::new(first.span.start(), end))
    }

    fn expect_identifier(&mut self, key: &str) -> Result<&'a Token, Diagnostic> {
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Identifier(_))) {
            Ok(self.take())
        } else {
            Err(self.error_at_current(key))
        }
    }

    fn parse_vector_dimension(
        &mut self,
    ) -> Result<Option<crate::ast::VectorDimension>, Diagnostic> {
        let open = self.take();
        let content_start = self.index;
        let mut depth = 1_u32;
        while self.index < self.tokens.len() && depth != 0 {
            match self.tokens[self.index].kind {
                TokenKind::Symbol(Symbol::LeftBracket) => depth += 1,
                TokenKind::Symbol(Symbol::RightBracket) => depth -= 1,
                _ => {}
            }
            if depth != 0 {
                self.index += 1;
            }
        }
        if depth != 0 {
            return Err(syntax_error_at("expected ']' in vector type", open.span));
        }
        let close = &self.tokens[self.index];
        let content = &self.tokens[content_start..self.index];
        let span = Span::new(open.span.start(), close.span.end());
        self.index += 1;
        match content {
            [] => Ok(None),
            [
                length @ Token {
                    kind: TokenKind::Integer(_),
                    ..
                },
            ] => Ok(Some(crate::ast::VectorDimension::Literal {
                value: written_length(length, span)?,
                span,
            })),
            _ if self.allow_expression_dimensions
                && let Some(parser) = self.parser =>
            {
                Ok(Some(crate::ast::VectorDimension::Expression(
                    parser.expression_in(content)?,
                )))
            }
            _ => Err(syntax_error_at(
                "vector dimensions in signatures and fields require an integer literal",
                span,
            )),
        }
    }
}

fn is_scalar_token(token: Option<&Token>) -> bool {
    matches!(
        token.map(|t| &t.kind),
        Some(TokenKind::Keyword(
            "BOOLEAN"
                | "BYTE"
                | "INT8"
                | "INT16"
                | "INT32"
                | "INT64"
                | "UINT16"
                | "UINT32"
                | "UINT64"
                | "FLOAT32"
                | "FLOAT64"
                | "INTEGER"
                | "FLOAT"
                | "TIMESTAMP"
                | "STRING"
                | "DATE"
                | "TIME"
                | "TIMEZONE"
        ))
    )
}

fn is_absence_token(token: Option<&Token>) -> bool {
    matches!(
        token.map(|t| &t.kind),
        Some(TokenKind::Keyword("NULL" | "NA" | "EOF"))
    )
}

/// The value of a length written in a type. A vector or region has at
/// most the largest `INTEGER` elements, whatever the type is for.
pub(super) fn written_length(length: &Token, span: Span) -> Result<u32, Diagnostic> {
    text(length)
        .parse::<i32>()
        .ok()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| {
            Diagnostic::single_text(
                crate::diagnostic::DiagId::NUMERIC_OVERFLOW,
                bn_catalog::text("frontend", "msg.vector_dimension_overflow"),
                span,
            )
        })
}

fn syntax_error_at(message: &str, span: Span) -> Diagnostic {
    Diagnostic::parse_message(message, span).unwrap_or_else(|_| Diagnostic {
        code: "E0100",
        message: bn_catalog::text("frontend", "msg.type_expected").into(),
        span,
        structured: None,
    })
}

pub(super) fn inferred_constant_type(
    initializer: &Expression,
) -> Result<crate::ast::TypeReference, Diagnostic> {
    let ExpressionKind::Literal(literal) = &initializer.kind else {
        return Err(Diagnostic::lexical(
            "CONST inference supports only BOOLEAN, INTEGER, FLOAT, and STRING literals",
            initializer.span,
        ));
    };
    let name = match literal {
        Literal::Boolean(_) => "BOOLEAN",
        Literal::Integer(_) => "INTEGER",
        Literal::Float(_) => "FLOAT",
        Literal::String(_) => "STRING",
        Literal::Special(_)
        | Literal::Null
        | Literal::NotAvailable
        | Literal::EndOfFile
        | Literal::TypeName(_) => {
            return Err(Diagnostic::lexical(
                "CONST inference does not support this literal; use AS TYPE",
                initializer.span,
            ));
        }
    };
    Ok(crate::ast::TypeReference {
        alternatives: vec![crate::ast::TypeAtom {
            name: name.into(),
            parts: Vec::new(),
            dimensions: Vec::new(),
            span: initializer.span,
        }],
        span: initializer.span,
    })
}
