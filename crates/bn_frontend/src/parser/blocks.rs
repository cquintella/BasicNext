//! Blocks and compound statements: bodies, class methods, loops, `FOR` and `IF`.
#![allow(clippy::wildcard_imports)]
use super::*;

impl Parser<'_> {
    pub(crate) fn block(
        &mut self,
        outer_end: &'static str,
    ) -> Result<(crate::source::Position, Vec<crate::ast::Statement>), Diagnostic> {
        match self.block_until(outer_end, false)? {
            (BlockTerm::End(end), statements) => Ok((end, statements)),
            (BlockTerm::Else | BlockTerm::Until(_), _) => unreachable!(),
        }
    }

    pub(crate) fn block_until(
        &mut self,
        outer_end: &'static str,
        stop_at_else: bool,
    ) -> Result<(BlockTerm, Vec<crate::ast::Statement>), Diagnostic> {
        if self.depth >= bn_limits::source::NESTING_DEPTH {
            return Err(super::nesting_too_deep(self.peek().span));
        }
        self.depth += 1;
        let block = crate::stack::guarded(|| self.unbounded_block(outer_end, stop_at_else));
        self.depth -= 1;
        block
    }

    fn unbounded_block(
        &mut self,
        outer_end: &'static str,
        stop_at_else: bool,
    ) -> Result<(BlockTerm, Vec<crate::ast::Statement>), Diagnostic> {
        let mut statements = Vec::new();
        loop {
            if self.eof() {
                return Err(self.error(format!("expected END {outer_end} before end of file")));
            }
            if self.newline_token() {
                self.take();
                continue;
            }
            if stop_at_else && self.keyword("ELSE") {
                return Ok((BlockTerm::Else, statements));
            }
            if outer_end == "REPEAT" && self.keyword("UNTIL") {
                let line = self.line_tokens();
                if line.len() == 1 {
                    return Err(self.error("UNTIL requires an expression"));
                }
                let condition = self.expression_in(&line[1..])?;
                self.consume_to_newline()?;
                return Ok((BlockTerm::Until(condition), statements));
            }
            if self.keyword("END") {
                self.take();
                let end = self.end_word()?;
                let position = self.previous().span.end;
                if end != outer_end {
                    return Err(self.error(format!("expected END {outer_end}, found END {end}")));
                }
                self.newline()?;
                return Ok((BlockTerm::End(position), statements));
            }
            if self.keyword("WHILE") {
                statements.push(self.loop_statement("WHILE")?);
                continue;
            }
            if self.keyword("IF") {
                statements.push(self.if_statement()?);
                continue;
            }
            if self.keyword("REPEAT") {
                statements.push(self.loop_statement("REPEAT")?);
                continue;
            }
            if self.keyword("FOR") {
                statements.push(self.loop_statement("FOR")?);
                continue;
            }
            if outer_end == "CLASS" && self.function_member_start() {
                statements.push(self.class_method()?);
                continue;
            }
            if outer_end == "INTERFACE" && self.keyword("FUNCTION") {
                let name = self.member_function_name()?;
                let (visibility, is_static) = self.member_modifiers();
                if self.override_modifier()? {
                    return Err(self.error(
                        "no OVERRIDE on INTERFACE functions (they are implemented, not overridden)",
                    ));
                }
                let parameters = self.member_function_parameters()?;
                let signature = self.member_function_signature()?;
                let start = self.take().span.start;
                self.consume_to_newline()?;
                let span = Span {
                    start,
                    end: self.previous().span.end,
                };
                statements.push(crate::ast::Statement::MemberFunction {
                    name,
                    visibility,
                    is_static,
                    is_override: false,
                    parameters,
                    signature,
                    body: None,
                    span,
                });
                continue;
            }
            statements.push(self.statement_node()?);
            self.consume_to_newline()?;
        }
    }

    fn class_method(&mut self) -> Result<crate::ast::Statement, Diagnostic> {
        let start = self.peek().span.start;
        let name = self.member_function_name()?;
        let (visibility, is_static) = self.member_modifiers();
        let is_override = self.override_modifier()?;
        let parameters = self.member_function_parameters()?;
        let signature = self.member_function_signature()?;
        self.consume_to_newline()?;
        if self.is_bodyless_class_member() {
            let span = Span {
                start,
                end: self.previous().span.end,
            };
            return Ok(crate::ast::Statement::MemberFunction {
                name,
                visibility,
                is_static,
                is_override,
                parameters,
                signature,
                body: None,
                span,
            });
        }
        let (end, body) = self.block("FUNCTION")?;
        let span = Span { start, end };
        Ok(crate::ast::Statement::MemberFunction {
            name,
            visibility,
            is_static,
            is_override,
            parameters,
            signature,
            body: Some(crate::ast::Block {
                statements: body,
                span,
            }),
            span,
        })
    }

    fn is_bodyless_class_member(&self) -> bool {
        let mut cursor = self.index;
        while matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            cursor += 1;
        }
        let Some(first) = self.tokens.get(cursor) else {
            return false;
        };
        match &first.kind {
            TokenKind::Keyword(word) if word == "END" => !matches!(
                self.tokens.get(cursor + 1).map(|token| &token.kind),
                Some(TokenKind::Keyword(next)) if next == "FUNCTION"
            ),
            TokenKind::Keyword(word)
                if matches!(
                    word.as_str(),
                    "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE" | "FUNCTION"
                ) =>
            {
                true
            }
            TokenKind::Identifier(_)
                if matches!(
                    self.tokens.get(cursor + 1).map(|token| &token.kind),
                    Some(TokenKind::Keyword(next)) if next == "AS"
                ) =>
            {
                true
            }
            TokenKind::Keyword(word) if word == "CONST" => {
                !self.has_matching_end_function_in_class(cursor)
            }
            _ => false,
        }
    }

    fn has_matching_end_function_in_class(&self, mut cursor: usize) -> bool {
        while let Some(token) = self.tokens.get(cursor) {
            match &token.kind {
                TokenKind::Eof => return false,
                TokenKind::Keyword(word) if word == "END" => {
                    if matches!(
                        self.tokens.get(cursor + 1).map(|next| &next.kind),
                        Some(TokenKind::Keyword(next)) if next == "FUNCTION"
                    ) {
                        return true;
                    }
                    if matches!(
                        self.tokens.get(cursor + 1).map(|next| &next.kind),
                        Some(TokenKind::Keyword(next)) if next == "CLASS"
                    ) {
                        return false;
                    }
                }
                TokenKind::Keyword(word)
                    if matches!(
                        word.as_str(),
                        "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE" | "FUNCTION"
                    ) =>
                {
                    return false;
                }
                _ => {}
            }
            cursor += 1;
        }
        false
    }

    pub(crate) fn loop_statement(
        &mut self,
        kind: &'static str,
    ) -> Result<crate::ast::Statement, Diagnostic> {
        let line = self.line_tokens();
        let condition = if kind == "WHILE" {
            Some(self.expression_in(&line[1..])?)
        } else {
            None
        };
        let for_header = if kind == "FOR" {
            Some(self.for_header(line)?)
        } else {
            None
        };
        let start = self.take().span.start;
        self.consume_to_newline()?;
        let mut repeat_condition = None;
        let (end, body) = if kind == "REPEAT" {
            let (term, body) = self.block_until("REPEAT", false)?;
            let BlockTerm::Until(repeat) = term else {
                return Err(self.error("expected UNTIL before END REPEAT"));
            };
            repeat_condition = Some(repeat);
            self.expect_keyword("END")?;
            if self.end_word()? != "REPEAT" {
                return Err(self.error("expected END REPEAT"));
            }
            let end = self.previous().span.end;
            self.newline()?;
            (end, body)
        } else {
            self.block(kind)?
        };
        let span = Span { start, end };
        Ok(match kind {
            "WHILE" => crate::ast::Statement::While {
                condition: condition.expect("while condition"),
                body: crate::ast::Block {
                    statements: body,
                    span,
                },
                span,
            },
            "REPEAT" => crate::ast::Statement::Repeat {
                body: crate::ast::Block {
                    statements: body,
                    span,
                },
                condition: repeat_condition.expect("repeat condition"),
                span,
            },
            "FOR" => crate::ast::Statement::For {
                header: for_header.expect("for header"),
                body: crate::ast::Block {
                    statements: body,
                    span,
                },
                span,
            },
            _ => unreachable!(),
        })
    }

    pub(crate) fn for_header(&self, line: &[Token]) -> Result<crate::ast::ForHeader, Diagnostic> {
        let name = |token: &Token| match &token.kind {
            TokenKind::Identifier(name) => Ok((name.clone(), token.span)),
            _ => Err(self.error("expected FOR variable name")),
        };
        let is_as = |token: &Token| matches!(&token.kind, TokenKind::Keyword(word) if word == "AS");
        if matches!(line.get(1).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if word == "EACH")
        {
            let variable_token = line
                .get(2)
                .ok_or_else(|| self.error("expected FOR EACH variable"))?;
            let (variable, variable_span) = name(variable_token)?;
            let in_index = line
                .iter()
                .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "IN"))
                .ok_or_else(|| {
                    self.error(bn_catalog::text("frontend", "msg.expected_in_in_for_each"))
                })?;
            let type_ref = if line.get(3).is_some_and(is_as) {
                if in_index <= 4 {
                    return Err(self.error(bn_catalog::text(
                        "frontend",
                        "msg.expected_a_type_in_for_each",
                    )));
                }
                Some(self.type_reference(&line[4..in_index], false)?)
            } else if in_index == 3 {
                None
            } else {
                return Err(self.error(bn_catalog::text("frontend", "msg.expected_in_in_for_each")));
            };
            return Ok(crate::ast::ForHeader::Each {
                variable,
                type_ref,
                variable_span,
                iterable: self.expression_in(&line[in_index + 1..])?,
            });
        }
        let variable_token = line
            .get(1)
            .ok_or_else(|| self.error("expected FOR variable"))?;
        let (variable, variable_span) = name(variable_token)?;
        let equal = line
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
            .ok_or_else(|| self.error("expected = in FOR"))?;
        let to = line
            .iter()
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "TO"))
            .ok_or_else(|| self.error("expected TO in FOR"))?;
        let step = line
            .iter()
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "STEP"));
        let type_ref = if line.get(2).is_some_and(is_as) {
            if equal <= 3 {
                return Err(self.error(bn_catalog::text(
                    "frontend",
                    "msg.expected_for_name_as_type_start_to_end",
                )));
            }
            Some(self.type_reference(&line[3..equal], false)?)
        } else if equal == 2 {
            None
        } else {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.expected_for_name_as_type_start_to_end",
            )));
        };
        if to <= equal || step.is_some_and(|step| step <= to) {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.expected_for_name_as_type_start_to_end",
            )));
        }
        Ok(crate::ast::ForHeader::Counted {
            variable,
            type_ref,
            variable_span,
            start: self.expression_in(&line[equal + 1..to])?,
            end: self.expression_in(&line[to + 1..step.unwrap_or(line.len())])?,
            step: step
                .map(|index| self.expression_in(&line[index + 1..]))
                .transpose()?,
        })
    }

    pub(crate) fn if_statement(&mut self) -> Result<crate::ast::Statement, Diagnostic> {
        let line = self.line_tokens();
        let then = line
            .iter()
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "THEN"))
            .ok_or_else(|| self.error("expected THEN after IF condition"))?;
        let condition = self.expression_in(&line[1..then])?;
        let start = self.take().span.start;
        if then + 1 < line.len() {
            let else_index = line[then + 1..]
                .iter()
                .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "ELSE"))
                .map(|index| index + then + 1);
            let true_end = else_index.unwrap_or(line.len());
            let true_statement = self.inline_simple_statement(&line[then + 1..true_end])?;
            let otherwise = if let Some(index) = else_index {
                Some(crate::ast::Block {
                    statements: vec![self.inline_simple_statement(&line[index + 1..])?],
                    span: Span {
                        start,
                        end: line.last().expect("if line").span.end,
                    },
                })
            } else {
                None
            };
            let end = line.last().expect("if line").span.end;
            self.consume_to_newline()?;
            return Ok(crate::ast::Statement::If {
                branches: vec![crate::ast::IfBranch {
                    condition,
                    body: crate::ast::Block {
                        statements: vec![true_statement],
                        span: Span { start, end },
                    },
                    span: Span { start, end },
                }],
                otherwise,
                span: Span { start, end },
            });
        }
        self.consume_to_newline()?;
        let (mut term, body) = self.block_until("IF", true)?;
        let mut branches = vec![crate::ast::IfBranch {
            condition,
            body: crate::ast::Block {
                statements: body,
                span: Span { start, end: start },
            },
            span: Span { start, end: start },
        }];
        let mut otherwise = None;
        while matches!(term, BlockTerm::Else) {
            self.take();
            if self.keyword("IF") {
                self.take();
                let line = self.line_tokens();
                let then = line
                    .iter()
                    .position(
                        |token| matches!(&token.kind, TokenKind::Keyword(word) if word == "THEN"),
                    )
                    .ok_or_else(|| self.error("expected THEN after ELSE IF condition"))?;
                let condition = self.expression_in(&line[..then])?;
                self.consume_to_newline()?;
                let (next, body) = self.block_until("IF", true)?;
                branches.push(crate::ast::IfBranch {
                    condition,
                    body: crate::ast::Block {
                        statements: body,
                        span: Span { start, end: start },
                    },
                    span: Span { start, end: start },
                });
                term = next;
            } else {
                self.newline()?;
                let (next, body) = self.block_until("IF", false)?;
                otherwise = Some(crate::ast::Block {
                    statements: body,
                    span: Span { start, end: start },
                });
                term = next;
            }
        }
        let BlockTerm::End(end) = term else {
            unreachable!()
        };
        let span = Span { start, end };
        for branch in &mut branches {
            branch.span.end = end;
            branch.body.span.end = end;
        }
        if let Some(body) = &mut otherwise {
            body.span.end = end;
        }
        Ok(crate::ast::Statement::If {
            branches,
            otherwise,
            span,
        })
    }

    pub(crate) fn inline_simple_statement(
        &self,
        tokens: &[Token],
    ) -> Result<crate::ast::Statement, Diagnostic> {
        if tokens.is_empty() {
            return Err(self.error("single-line IF requires a statement after THEN/ELSE"));
        }
        // `EXIT WHILE` names the loop; it is not a nested `WHILE` (C5).
        if matches!(&tokens[0].kind, TokenKind::Keyword(word) if matches!(word.as_str(), "IF" | "WHILE" | "REPEAT" | "FOR"))
        {
            return Err(self.error("single-line IF branches cannot contain compound statements"));
        }
        let mut owned = tokens.to_vec();
        let end = owned.last().expect("non-empty inline statement").span.end;
        owned.push(Token {
            kind: TokenKind::Newline,
            span: Span { start: end, end },
        });
        let parser = Parser {
            tokens: &owned,
            index: 0,
            source_name: self.source_name.clone(),
            depth: self.depth,
        };
        parser.statement_node()
    }

    pub(crate) fn end_word(&mut self) -> Result<&'static str, Diagnostic> {
        for word in [
            "FUNCTION",
            "CLASS",
            "STRUCT",
            "INTERFACE",
            "IF",
            "WHILE",
            "REPEAT",
            "FOR",
        ] {
            if self.keyword(word) {
                self.take();
                return Ok(word);
            }
        }
        Err(self.error("expected a compound form after END"))
    }
}
