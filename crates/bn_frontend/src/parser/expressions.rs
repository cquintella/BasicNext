#![allow(clippy::wildcard_imports)]
use super::*;

/// The binding level of `**`. A unary `-` or `NOT` parses its operand from
/// this level, so the operand takes in a power: `-2 ** 2` is `-(2 ** 2)`
/// (`0.7.ebnf` `unary-expression`; 0.7.md "Operators").
const POWER_PRECEDENCE: u8 = 10;

pub(crate) struct ExpressionParser<'a> {
    pub(crate) tokens: &'a [Token],
    pub(crate) index: usize,
    /// Nesting levels open at the cursor: the enclosing blocks plus the
    /// parentheses and brackets taken and not yet closed.
    pub(crate) depth: usize,
}

impl<'a> ExpressionParser<'a> {
    pub(crate) fn expression(&mut self, minimum: u8) -> Result<Expression, Diagnostic> {
        if self.depth > bn_limits::source::NESTING_DEPTH {
            return Err(super::nesting_too_deep(self.peek().span));
        }
        crate::stack::guarded(|| self.unbounded_expression(minimum))
    }

    fn unbounded_expression(&mut self, minimum: u8) -> Result<Expression, Diagnostic> {
        let mut left = self.unary()?;
        let mut last_was_is = false;
        loop {
            if self.at_end() {
                break;
            }
            let Some((precedence, right_associative)) = self.binary() else {
                break;
            };
            if precedence < minimum {
                break;
            }
            if last_was_is && precedence >= 5 {
                return Err(self.error(bn_catalog::text("frontend", "msg.is_non_associative")));
            }
            let operator = text(self.take());
            // `x IS NOT T` is `NOT (x IS T)` (0.7.md, "`IS NOT`"), so every rule
            // of the test and of its negation holds for it.
            let negated = operator == "IS" && self.keyword("NOT");
            if negated {
                self.take();
            }
            let right = if operator == "IS" {
                self.is_test(negated)?
            } else {
                self.expression(precedence + u8::from(!right_associative))?
            };
            last_was_is = operator == "IS";
            let span = Span::new(left.span.start(), right.span.end());
            left = Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::Binary {
                    operator,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
            if negated {
                left = Expression {
                    id: ExprId::fresh(),
                    kind: ExpressionKind::Unary {
                        operator: "NOT".into(),
                        operand: Box::new(left),
                    },
                    span,
                };
            }
        }
        Ok(left)
    }

    /// Parses `unary-expression`: `NOT` or `-` over a power/unary operand, or
    /// a `postfix-expression` (`0.7.ebnf`, BDFL decision 2026-12-29).
    fn unary(&mut self) -> Result<Expression, Diagnostic> {
        if self.keyword("NOT") || self.symbol(Symbol::Minus) {
            let token = self.take();
            let operand = self.expression(POWER_PRECEDENCE)?;
            let end = operand.span.end();
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::Unary {
                    operator: text(token),
                    operand: Box::new(operand),
                },
                span: Span::new(token.span.start(), end),
            });
        }
        self.postfix()
    }

    /// Parses `postfix-expression`: a primary plus suffixes, or a prefix/postfix
    /// increment. Postfix suffixes do not attach after `++`/`--` or binary `IS`
    /// without explicit parentheses (`0.7.ebnf`, BDFL decision 2026-12-29).
    fn postfix(&mut self) -> Result<Expression, Diagnostic> {
        if self.symbol(Symbol::Increment) || self.symbol(Symbol::Decrement) {
            // increment-expression (prefix): `++target`. The operand must be a
            // direct assignment target (no parentheses, no binary operators),
            // so `++a * 2` is `(++a) * 2` and `++(a)` is rejected; a postfix
            // `++` on the operand is rejected as chaining, and no suffix
            // attaches without parentheses (`(++a) AS T`).
            let token = self.take();
            if self.symbol(Symbol::LeftParen) {
                return Err(syntax_error(
                    bn_catalog::text("frontend", "msg.increment_target"),
                    token.span,
                ));
            }
            let operand = self.postfix()?;
            return Self::increment(operand, token, true);
        }
        let parenthesized_primary = self.symbol(Symbol::LeftParen);
        let mut left = self.prefix()?;
        loop {
            if self.at_end() {
                break;
            }
            if self.symbol(Symbol::Increment) || self.symbol(Symbol::Decrement) {
                let token = self.take();
                if parenthesized_primary {
                    return Err(syntax_error(
                        bn_catalog::text("frontend", "msg.increment_target"),
                        token.span,
                    ));
                }
                return Self::increment(left, token, false);
            }
            if self.symbol(Symbol::LeftParen) {
                left = self.call(left)?;
                continue;
            }
            if self.symbol(Symbol::Dot) {
                left = self.member(left)?;
                continue;
            }
            if self.symbol(Symbol::LeftBracket) {
                left = self.index(left)?;
                continue;
            }
            if self.keyword("AS") {
                left = self.cast(left)?;
                continue;
            }
            break;
        }
        Ok(left)
    }

    /// Wraps `target` in an increment-expression after `++`/`--` was seen
    /// (prefix: the token precedes the target; postfix: it follows).
    fn increment(
        target: Expression,
        token: &Token,
        prefix: bool,
    ) -> Result<Expression, Diagnostic> {
        if matches!(target.kind, ExpressionKind::Increment { .. }) {
            return Err(syntax_error("++ and -- cannot be chained", token.span));
        }
        if !matches!(
            target.kind,
            ExpressionKind::Name { .. }
                | ExpressionKind::Member { .. }
                | ExpressionKind::Index { .. }
        ) {
            return Err(syntax_error(
                bn_catalog::text("frontend", "msg.increment_target"),
                token.span,
            ));
        }
        let delta = if matches!(token.kind, TokenKind::Symbol(Symbol::Increment)) {
            1
        } else {
            -1
        };
        let span = if prefix {
            Span::new(token.span.start(), target.span.end())
        } else {
            Span::new(target.span.start(), token.span.end())
        };
        Ok(Expression {
            id: ExprId::fresh(),
            kind: ExpressionKind::Increment {
                target: Box::new(target),
                delta,
                prefix,
            },
            span,
        })
    }

    #[allow(clippy::too_many_lines)] // Primary-expression alternatives mirror the grammar.
    fn prefix(&mut self) -> Result<Expression, Diagnostic> {
        if self.keyword("ASYNC") {
            return self.async_submit();
        }
        if self.keyword("AWAIT") {
            return self.await_expression();
        }
        if self.keyword("INPUT") {
            let start = self.take().span.start();
            self.expect_symbol(Symbol::LeftParen)?;
            let end = self.expect_symbol(Symbol::RightParen)?.end();
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::Input { prompt: None },
                span: Span::new(start, end),
            });
        }
        if self.keyword("LEN") {
            return self.operand_form(|operand| ExpressionKind::Length { operand });
        }
        if self.keyword("SIZEOF") {
            return self.operand_form(|operand| ExpressionKind::SizeOf { operand });
        }
        if self.keyword("HOST") {
            let start = self.take().span.start();
            self.expect_symbol(Symbol::Dot)?;
            let name_token = self.take();
            let TokenKind::Identifier(name) = &name_token.kind else {
                return Err(self.error("expected host capability name"));
            };
            require_host_capability_name(name).map_err(|message| self.error(message))?;
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::HostCapability { name: name.clone() },
                span: Span::new(start, name_token.span.end()),
            });
        }
        if self.keyword("NEW") {
            let start = self.take().span.start();
            let type_token = self.take();
            let mut type_name = text(type_token);
            if type_name.is_empty() {
                return Err(self.error("expected type after NEW"));
            }
            let region = type_name == "STRING"
                || matches!(
                    type_name.as_str(),
                    "BYTE"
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
                );
            if !region && !matches!(type_token.kind, TokenKind::Identifier(_)) {
                return Err(self.error(bn_catalog::text("frontend", "msg.new_type")));
            }
            while !region && self.symbol(Symbol::Dot) {
                self.take();
                type_name.push('.');
                type_name.push_str(&text(self.identifier_token()?));
            }
            let mut arguments = Vec::new();
            if self.symbol(Symbol::LeftBracket) {
                if !region {
                    return Err(self.error("CLASS construction requires parentheses"));
                }
                self.take();
                arguments.push(self.expression(0)?);
                let end = self.expect_symbol(Symbol::RightBracket)?.end();
                return Ok(Expression {
                    id: ExprId::fresh(),
                    kind: ExpressionKind::New {
                        type_name,
                        arguments,
                    },
                    span: Span::new(start, end),
                });
            }
            if self.symbol(Symbol::LeftParen) {
                if region {
                    return Err(self.error(bn_catalog::text("frontend", "msg.new_region_brackets")));
                }
                self.take();
                if !self.symbol(Symbol::RightParen) {
                    loop {
                        arguments.push(self.expression(0)?);
                        if !self.symbol(Symbol::Comma) {
                            break;
                        }
                        self.take();
                    }
                }
                let end = self.expect_symbol(Symbol::RightParen)?.end();
                return Ok(Expression {
                    id: ExprId::fresh(),
                    kind: ExpressionKind::New {
                        type_name,
                        arguments,
                    },
                    span: Span::new(start, end),
                });
            }
            if !region {
                return Err(self.error("CLASS construction requires parentheses"));
            }
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::New {
                    type_name,
                    arguments,
                },
                span: Span::new(start, type_token.span.end()),
            });
        }
        if self.symbol(Symbol::LeftBracket) {
            let start = self.take().span.start();
            let mut values = Vec::new();
            if !self.symbol(Symbol::RightBracket) {
                loop {
                    values.push(self.expression(0)?);
                    if !self.symbol(Symbol::Comma) {
                        break;
                    }
                    self.take();
                }
            }
            let end = self.expect_symbol(Symbol::RightBracket)?.end();
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::Vector { values },
                span: Span::new(start, end),
            });
        }
        if self.symbol(Symbol::LeftParen) {
            self.take();
            let expression = self.expression(0)?;
            self.expect_symbol(Symbol::RightParen)?;
            return Ok(expression);
        }
        if self.keyword("SUPER") {
            return self.super_call();
        }
        if matches!(
            *self.peek_kind(),
            TokenKind::Identifier(_)
                | TokenKind::Integer(_)
                | TokenKind::Float(_)
                | TokenKind::String(_)
                | TokenKind::Special(_)
        ) || self.keyword("TRUE")
            || self.keyword("FALSE")
            || self.keyword("NULL")
            || self.keyword("NA")
            || self.keyword("EOF")
            || self.keyword("SELF")
            || matches!(self.peek_kind(), TokenKind::Keyword(word) if matches!(*word, "BOOLEAN" | "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16" | "UINT32" | "UINT64" | "FLOAT32" | "FLOAT64" | "INTEGER" | "FLOAT" | "TIMESTAMP" | "STRING"))
        {
            let token = self.take();
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: expression_atom(token),
                span: token.span,
            });
        }
        Err(self.error("expected expression"))
    }

    /// `super-call = "SUPER" ( call-suffix | member-suffix call-suffix )`
    /// (BDFL decision, 2026-12-29): bare `SUPER` and uncalled `SUPER.Name`
    /// are rejected directly with `INVALID_SUPER`.
    fn super_call(&mut self) -> Result<Expression, Diagnostic> {
        let super_token = self.take();
        let super_expr = Expression {
            id: ExprId::fresh(),
            kind: ExpressionKind::Super,
            span: super_token.span,
        };
        if self.symbol(Symbol::LeftParen) {
            return self.call(super_expr);
        }
        if self.symbol(Symbol::Dot) {
            let member = self.member(super_expr)?;
            if self.symbol(Symbol::LeftParen) {
                return self.call(member);
            }
            return Err(invalid_super_error(member.span));
        }
        Err(invalid_super_error(super_token.span))
    }

    fn async_submit(&mut self) -> Result<Expression, Diagnostic> {
        let start = self.take().span.start();
        // `ASYNC(Function[, arg1, ...])`: core pool submission. Queue
        // submission uses the ordinary method form `queue.Async(Function, ...)`.
        self.expect_symbol(Symbol::LeftParen)?;
        let target_parenthesized = self.symbol(Symbol::LeftParen);
        let target = self.expression(0)?;
        if target_parenthesized || !matches!(target.kind, ExpressionKind::Name { .. }) {
            return Err(async_target_error(target.span));
        }
        let mut arguments = Vec::new();
        while self.symbol(Symbol::Comma) {
            self.take();
            arguments.push(self.expression(0)?);
        }
        let end = self.expect_symbol(Symbol::RightParen)?.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(start, end),
            kind: ExpressionKind::AsyncCoreSubmit {
                target: Box::new(target),
                arguments,
            },
        })
    }

    fn await_expression(&mut self) -> Result<Expression, Diagnostic> {
        let start = self.take().span.start();
        self.expect_symbol(Symbol::LeftParen)?;
        let ticket = self.expression(0)?;
        self.expect_symbol(Symbol::Comma)?;
        let timeout = self.expression(0)?;
        let end = self.expect_symbol(Symbol::RightParen)?.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(start, end),
            kind: ExpressionKind::Await {
                handle: Box::new(ticket),
                timeout: Box::new(timeout),
            },
        })
    }
    fn call(&mut self, callee: Expression) -> Result<Expression, Diagnostic> {
        self.take();
        let mut arguments = Vec::new();
        if !self.symbol(Symbol::RightParen) {
            loop {
                arguments.push(self.expression(0)?);
                if !self.symbol(Symbol::Comma) {
                    break;
                }
                self.take();
            }
        }
        let end = self.expect_symbol(Symbol::RightParen)?.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(callee.span.start(), end),
            kind: ExpressionKind::Call {
                callee: Box::new(callee),
                arguments,
            },
        })
    }
    fn member(&mut self, object: Expression) -> Result<Expression, Diagnostic> {
        self.take();
        let token = self.identifier_token()?;
        let end = token.span.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(object.span.start(), end),
            kind: ExpressionKind::Member {
                object: Box::new(object),
                name: match &token.kind {
                    TokenKind::Identifier(name) => name.clone(),
                    _ => unreachable!(),
                },
            },
        })
    }
    fn index(&mut self, object: Expression) -> Result<Expression, Diagnostic> {
        self.take();
        let index = self.expression(0)?;
        let end = self.expect_symbol(Symbol::RightBracket)?.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(object.span.start(), end),
            kind: ExpressionKind::Index {
                object: Box::new(object),
                index: Box::new(index),
            },
        })
    }
    fn cast(&mut self, value: Expression) -> Result<Expression, Diagnostic> {
        self.take();
        if !matches!(self.peek_kind(), TokenKind::Keyword(word) if matches!(*word, "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16" | "UINT32" | "UINT64" | "FLOAT32" | "FLOAT64" | "INTEGER" | "FLOAT" | "TIMESTAMP" | "BOOLEAN" | "STRING"))
        {
            return Err(self.error("expected numeric type, BOOLEAN, or STRING after AS"));
        }
        let type_token = self.take();
        let end = type_token.span.end();
        Ok(Expression {
            id: ExprId::fresh(),
            span: Span::new(value.span.start(), end),
            kind: ExpressionKind::Cast {
                value: Box::new(value),
                type_ref: crate::ast::TypeReference {
                    alternatives: vec![crate::ast::TypeAtom {
                        name: text(type_token),
                        parts: Vec::new(),
                        dimensions: Vec::new(),
                        span: type_token.span,
                    }],
                    span: type_token.span,
                },
            },
        })
    }
    /// Parses the right-hand side of `IS` / `IS NOT`: a valid `is-type-test`
    /// (with optional `AS name` only when positive) or a literal test (`NULL`,
    /// `NA`, `EOF`, `NAN`, `INF`, `-INF`) (`0.7.ebnf`, BDFL decision 2026-12-29).
    fn is_test(&mut self, negated: bool) -> Result<Expression, Diagnostic> {
        if self.is_grouped_function_type_start() {
            return self.grouped_function_type_test(negated);
        }
        if self.type_test_start() {
            return self.type_test(negated);
        }
        if self.keyword("NULL")
            || self.keyword("NA")
            || self.keyword("EOF")
            || matches!(self.peek_kind(), TokenKind::Special("NAN" | "INF"))
        {
            let token = self.take();
            if self.keyword("AS") {
                return Err(self.error(bn_catalog::text("frontend", "msg.is_literal_binding")));
            }
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: expression_atom(token),
                span: token.span,
            });
        }
        if self.symbol(Symbol::Minus)
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(TokenKind::Special("INF"))
            )
        {
            let minus = self.take();
            let inf = self.take();
            if self.keyword("AS") {
                return Err(self.error(bn_catalog::text("frontend", "msg.is_literal_binding")));
            }
            return Ok(Expression {
                id: ExprId::fresh(),
                kind: ExpressionKind::Unary {
                    operator: text(minus),
                    operand: Box::new(Expression {
                        id: ExprId::fresh(),
                        kind: expression_atom(inf),
                        span: inf.span,
                    }),
                },
                span: Span::new(minus.span.start(), inf.span.end()),
            });
        }
        Err(self.error(bn_catalog::text("frontend", "msg.is_test_expected")))
    }

    fn is_grouped_function_type_start(&self) -> bool {
        self.symbol(Symbol::LeftParen)
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(TokenKind::Keyword("FUNCTION"))
            )
    }

    fn grouped_function_type_test(&mut self, negated: bool) -> Result<Expression, Diagnostic> {
        let open_index = self.index;
        let open_span = self.peek().span;
        let mut depth = 0_usize;
        let mut close_index = None;
        for (offset, token) in self.tokens[open_index..].iter().enumerate() {
            match token.kind {
                TokenKind::Symbol(Symbol::LeftParen) => depth += 1,
                TokenKind::Symbol(Symbol::RightParen) => {
                    depth -= 1;
                    if depth == 0 {
                        close_index = Some(open_index + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close_index) = close_index else {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.is_function_type_unclosed",
            )));
        };
        let slice = &self.tokens[open_index..=close_index];
        let atom =
            type_references::parse_grouped_function_type_slice(slice, self.depth, open_span)?;
        let span = atom.span;
        self.index = close_index + 1;
        let name = self.tested_name_if_allowed(negated)?;
        let end = name.as_ref().map_or(span.end(), |tested| tested.span.end());
        Ok(Expression {
            id: ExprId::fresh(),
            kind: ExpressionKind::TypeTest {
                type_ref: crate::ast::TypeReference {
                    alternatives: vec![atom],
                    span,
                },
                name,
            },
            span: Span::new(span.start(), end),
        })
    }

    fn type_test_start(&self) -> bool {
        matches!(*self.peek_kind(), TokenKind::Identifier(_))
            || matches!(self.peek_kind(), TokenKind::Keyword(word) if matches!(*word,
                "BOOLEAN" | "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16"
                | "UINT32" | "UINT64" | "FLOAT32" | "FLOAT64" | "INTEGER" | "FLOAT"
                | "TIMESTAMP" | "STRING" | "DATE" | "TIME" | "TIMEZONE" | "POINTER"))
    }
    fn type_test(&mut self, negated: bool) -> Result<Expression, Diagnostic> {
        let first = self.take();
        let mut tokens = vec![first];
        if matches!(&first.kind, TokenKind::Keyword(word) if *word == "POINTER") {
            if !self.keyword("TO") {
                return Err(self.error("expected TO in POINTER type test"));
            }
            tokens.push(self.take());
            if matches!(self.peek_kind(), TokenKind::Keyword(word) if matches!(*word,
                "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16" | "UINT32"
                | "UINT64" | "FLOAT32" | "FLOAT64" | "INTEGER" | "FLOAT" | "TIMESTAMP"
                | "VOID" | "STRING"))
            {
                tokens.push(self.take());
            } else if matches!(*self.peek_kind(), TokenKind::Identifier(_)) {
                tokens.push(self.take());
                while !self.at_end() && self.symbol(Symbol::Dot) {
                    tokens.push(self.take());
                    tokens.push(self.identifier_token()?);
                }
            } else {
                return Err(self.error(bn_catalog::text("frontend", "msg.pointer_test_element")));
            }
            if !self.at_end() && self.symbol(Symbol::LeftBracket) {
                tokens.push(self.take());
                if !self.symbol(Symbol::RightBracket) {
                    if !matches!(*self.peek_kind(), TokenKind::Integer(_)) {
                        return Err(self.error("pointer shape requires an integer literal"));
                    }
                    let length = self.take();
                    super::type_references::written_length(length, length.span)?;
                    tokens.push(length);
                }
                if !self.symbol(Symbol::RightBracket) {
                    return Err(self.error("expected ] in pointer type test"));
                }
                tokens.push(self.take());
            }
        } else if matches!(first.kind, TokenKind::Identifier(_)) {
            while !self.at_end() && self.symbol(Symbol::Dot) {
                tokens.push(self.take());
                tokens.push(self.identifier_token()?);
            }
        }
        // `vector-type` in `is-test` (0.7.ebnf): `x IS INT32[2]` tests the
        // vector type; it is not `(x IS INT32)[2]`.
        let mut dimensions = Vec::new();
        if !matches!(&first.kind, TokenKind::Keyword(word) if *word == "POINTER") {
            // `open-vector-type`: only the first dimension may be left open.
            if let Some(group @ [open, close]) = self.tokens.get(self.index..self.index + 2)
                && matches!(open.kind, TokenKind::Symbol(Symbol::LeftBracket))
                && matches!(close.kind, TokenKind::Symbol(Symbol::RightBracket))
            {
                tokens.extend(group);
                self.index += 2;
            }
            while let Some(group @ [open, size, close]) =
                self.tokens.get(self.index..self.index + 3)
                && matches!(open.kind, TokenKind::Symbol(Symbol::LeftBracket))
                && matches!(close.kind, TokenKind::Symbol(Symbol::RightBracket))
                && matches!(size.kind, TokenKind::Integer(_))
            {
                let span = Span::new(open.span.start(), close.span.end());
                dimensions.push(crate::ast::VectorDimension::Literal {
                    value: super::type_references::written_length(size, span)?,
                    span,
                });
                tokens.extend(group);
                self.index += 3;
            }
        }
        let span = Span::new(
            first.span.start(),
            tokens.last().expect("type test token").span.end(),
        );
        let name = self.tested_name_if_allowed(negated)?;
        let end = name.as_ref().map_or(span.end(), |name| name.span.end());
        let atom = crate::ast::TypeAtom {
            name: text(first),
            parts: tokens.iter().skip(1).map(|token| text(token)).collect(),
            dimensions,
            span,
        };
        Ok(Expression {
            id: ExprId::fresh(),
            kind: ExpressionKind::TypeTest {
                type_ref: crate::ast::TypeReference {
                    alternatives: vec![atom],
                    span,
                },
                name,
            },
            span: Span::new(span.start(), end),
        })
    }

    /// `AS name` after a positive type test; forbidden after `IS NOT`
    /// (`0.7.ebnf`, BDFL decision 2026-12-29).
    fn tested_name_if_allowed(
        &mut self,
        negated: bool,
    ) -> Result<Option<crate::ast::TestedName>, Diagnostic> {
        let Some([as_word, token]) = self.tokens.get(self.index..self.index + 2) else {
            return Ok(None);
        };
        // A reserved word after `AS` is a type, not a name: no name is given here.
        if as_word.kind != TokenKind::Keyword("AS")
            || !matches!(token.kind, TokenKind::Identifier(_))
        {
            return Ok(None);
        }
        if negated {
            return Err(syntax_error(
                bn_catalog::text("frontend", "msg.is_not_binding"),
                as_word.span,
            ));
        }
        let (name, span) = declared_name(
            token,
            bn_catalog::text("frontend", "msg.expected_identifier"),
        )?;
        self.index += 2;
        Ok(Some(crate::ast::TestedName { name, span }))
    }
    fn binary(&self) -> Option<(u8, bool)> {
        let value = match self.peek_kind() {
            TokenKind::Keyword(word) => match *word {
                "OR" => (1, false),
                "XOR" => (2, false),
                "AND" => (3, false),
                "IS" => (5, false),
                "SHL" | "SHR" => (7, false),
                "DIV" => (9, false),
                _ => return None,
            },
            TokenKind::Symbol(Symbol::Assign | Symbol::NotEqual) => (4, false),
            TokenKind::Symbol(
                Symbol::Less | Symbol::LessEqual | Symbol::Greater | Symbol::GreaterEqual,
            ) => (6, false),
            TokenKind::Symbol(Symbol::Plus | Symbol::Minus) => (8, false),
            TokenKind::Symbol(Symbol::Star | Symbol::Slash | Symbol::Percent) => (9, false),
            TokenKind::Symbol(Symbol::Power) => (POWER_PRECEDENCE, true),
            _ => return None,
        };
        Some(value)
    }
    fn operand_form(
        &mut self,
        wrap: impl FnOnce(Box<Expression>) -> ExpressionKind,
    ) -> Result<Expression, Diagnostic> {
        let start = self.take().span.start();
        self.expect_symbol(Symbol::LeftParen)?;
        let operand = Box::new(self.expression(0)?);
        let end = self.expect_symbol(Symbol::RightParen)?.end();
        Ok(Expression {
            id: ExprId::fresh(),
            kind: wrap(operand),
            span: Span::new(start, end),
        })
    }

    fn keyword(&self, word: &str) -> bool {
        matches!(self.peek_kind(), TokenKind::Keyword(value) if *value == word)
    }
    fn symbol(&self, symbol: Symbol) -> bool {
        matches!(*self.peek_kind(), TokenKind::Symbol(value) if value == symbol)
    }
    fn expect_symbol(&mut self, symbol: Symbol) -> Result<Span, Diagnostic> {
        if self.symbol(symbol) {
            Ok(self.take().span)
        } else {
            Err(self.error("expected punctuation"))
        }
    }
    fn identifier_token(&mut self) -> Result<&'a Token, Diagnostic> {
        if matches!(*self.peek_kind(), TokenKind::Identifier(_)) {
            Ok(self.take())
        } else {
            Err(self.error("expected identifier"))
        }
    }
    /// Token kind at the cursor; `Eof` past the end so no real token is ever
    /// re-read (a slice without a trailing `EOF` must still terminate).
    pub(crate) fn peek_kind(&self) -> &'a TokenKind {
        static EOF: TokenKind = TokenKind::Eof;
        self.tokens
            .get(self.index)
            .map_or(&EOF, |token| &token.kind)
    }
    /// Token at the cursor, or the last token past the end (for spans only).
    pub(crate) fn peek(&self) -> &'a Token {
        if self.index < self.tokens.len() {
            &self.tokens[self.index]
        } else {
            self.tokens.last().expect("token stream is not empty")
        }
    }
    pub(crate) fn at_end(&self) -> bool {
        self.index >= self.tokens.len()
    }
    fn take(&mut self) -> &'a Token {
        let token = self.peek();
        if self.index < self.tokens.len() {
            self.index += 1;
            match token.kind {
                TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => self.depth += 1,
                TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => {
                    self.depth = self.depth.saturating_sub(1);
                }
                _ => {}
            }
        }
        token
    }
    pub(crate) fn error(&self, message: impl Into<String>) -> Diagnostic {
        syntax_error(message, self.peek().span)
    }
}

fn syntax_error(message: impl Into<String>, span: Span) -> Diagnostic {
    let message = message.into();
    Diagnostic::parse_message(&message, span).unwrap_or_else(|_| Diagnostic {
        code: "E0100",
        message: "parser error".into(),
        span,
        structured: None,
    })
}

/// `INVALID_SUPER`: bare `SUPER` or `SUPER.Name` without a call.
fn invalid_super_error(span: Span) -> Diagnostic {
    use crate::diagnostic::{DiagId, DiagnosticValue, Label, LabelStyle};
    Diagnostic::structured(
        DiagId::INVALID_SUPER,
        vec![(
            "message".into(),
            DiagnosticValue::Text(bn_catalog::text("frontend", "msg.super_call_only").into()),
        )],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("INVALID_SUPER takes one message argument")
}

/// `ASYNC_TARGET`: an `ASYNC` submission whose target is not a named function.
fn async_target_error(span: Span) -> Diagnostic {
    use crate::diagnostic::{DiagId, DiagnosticValue, Label, LabelStyle};
    Diagnostic::structured(
        DiagId::ASYNC_TARGET,
        vec![(
            "message".into(),
            DiagnosticValue::Text(
                bn_catalog::text("frontend", "msg.async_requires_named_target").into(),
            ),
        )],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("ASYNC_TARGET takes one message argument")
}
