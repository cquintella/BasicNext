//! Simple statements, assignment and destructuring `LET`.
#![allow(clippy::wildcard_imports)]
use super::*;

impl<'a> Parser<'a> {
    #[allow(clippy::too_many_lines)] // Grammar alternatives are easier to audit together.
    pub(crate) fn statement_node(&self) -> Result<crate::ast::Statement, Diagnostic> {
        use crate::ast::Statement;
        let line = self.line_tokens();
        let end = line
            .last()
            .ok_or_else(|| self.error("expected statement"))?
            .span
            .end();
        let span = Span::new(
            line.first()
                .ok_or_else(|| self.error("expected statement"))?
                .span
                .start(),
            end,
        );
        // increment-statement: a line that is exactly `target++` / `target--`
        // or `++target` / `--target` desugars to the compound assignment
        // `+= 1` / `-= 1` (0.5.2 S1; its value is discarded). Any other use
        // of ++/-- is an increment-expression handled by the expression
        // parser (0.6.1 S1'), e.g. `PRINT i++` or `x = ++i`.
        let is_increment_token = |token: &Token| {
            matches!(
                token.kind,
                TokenKind::Symbol(Symbol::Increment | Symbol::Decrement)
            )
        };
        let bare_increment = if line.len() >= 2 && is_increment_token(&line[line.len() - 1]) {
            Some((&line[..line.len() - 1], &line[line.len() - 1]))
        } else if line.len() >= 2 && is_increment_token(&line[0]) {
            Some((&line[1..], &line[0]))
        } else {
            None
        };
        if let Some((target_tokens, operator_token)) = bare_increment
            && let Ok(target) = self.expression_in(target_tokens)
            && matches!(
                target.kind,
                ExpressionKind::Name { .. }
                    | ExpressionKind::Member { .. }
                    | ExpressionKind::Index { .. }
            )
        {
            let operator = if matches!(operator_token.kind, TokenKind::Symbol(Symbol::Increment)) {
                "PlusAssign"
            } else {
                "MinusAssign"
            };
            return Ok(Statement::assignment(
                target,
                operator.into(),
                Expression {
                    id: ExprId::fresh(),
                    kind: ExpressionKind::Literal(crate::ast::Literal::Integer("1".into())),
                    span: operator_token.span,
                },
                span,
            ));
        }
        let mut field_start = 0;
        while matches!(line.get(field_start).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if matches!(*word, "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC"))
        {
            field_start += 1;
        }
        if matches!(
            line.get(field_start).map(|token| &token.kind),
            Some(TokenKind::Identifier(_))
        ) && matches!(line.get(field_start + 1).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if *word == "AS")
        {
            let name = match &line[field_start].kind {
                TokenKind::Identifier(name) => name.clone(),
                _ => unreachable!(),
            };
            let type_ref = self.type_reference(&line[field_start + 2..], false)?;
            if line.windows(2).any(|pair| matches!((&pair[0].kind, &pair[1].kind), (TokenKind::Keyword(word), TokenKind::Symbol(Symbol::LeftBracket)) if *word == "VOID")) { return Err(self.error("VOID cannot be used as a vector element type")); }
            let initializer = line
                .iter()
                .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
                .map(|index| self.expression_in(&line[index + 1..]))
                .transpose()?;
            return Ok(Statement::Binding {
                constant: false,
                visibility: line[..field_start]
                    .iter()
                    .find_map(|token| match &token.kind {
                        TokenKind::Keyword(word) if *word == "PUBLIC" => {
                            Some(crate::ast::Visibility::Public)
                        }
                        TokenKind::Keyword(word) if *word == "PRIVATE" => {
                            Some(crate::ast::Visibility::Private)
                        }
                        TokenKind::Keyword(word) if *word == "PROTECTED" => {
                            Some(crate::ast::Visibility::Protected)
                        }
                        _ => None,
                    }),
                is_static: line[..field_start].iter().any(
                    |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "STATIC"),
                ),
                name,
                additional_names: Vec::new(),
                additional_name_spans: Vec::new(),
                type_ref,
                initialized: initializer.is_some(),
                initializer,
                additional_initializers: Vec::new(),
                supplied: false,
                span,
            });
        }
        if self.keyword("LET")
            && matches!(
                line.get(1).map(|token| &token.kind),
                Some(TokenKind::Symbol(Symbol::LeftBracket))
            )
        {
            return self.destructuring_let(line, span);
        }
        if self.keyword("LET") || self.keyword("CONST") {
            let as_index = line
                .iter()
                .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "AS"));
            if self.keyword("CONST") && as_index.is_none() {
                let assign = line
                    .iter()
                    .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
                    .ok_or_else(|| self.error("CONST requires an initializer"))?;
                if assign != 2 || line.len() <= assign + 1 {
                    return Err(self.error("inferred CONST requires one name and one literal"));
                }
                let TokenKind::Identifier(name) = &line[1].kind else {
                    return Err(
                        self.error(bn_catalog::text("frontend", "msg.expected_binding_name"))
                    );
                };
                let initializer = negative_literal(self.expression_in(&line[assign + 1..])?);
                return Ok(Statement::Binding {
                    constant: true,
                    visibility: None,
                    is_static: false,
                    name: name.clone(),
                    additional_names: Vec::new(),
                    additional_name_spans: Vec::new(),
                    type_ref: type_references::inferred_constant_type(&initializer)?,
                    initialized: true,
                    initializer: Some(initializer),
                    additional_initializers: Vec::new(),
                    supplied: false,
                    span,
                });
            }
            let as_index =
                as_index.ok_or_else(|| self.error("a binding declaration requires AS TYPE"))?;
            let name_parts = line[1..as_index]
                .split(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Comma)))
                .map(|part| match part {
                    [
                        Token {
                            kind: TokenKind::Identifier(name),
                            span,
                        },
                    ] => Ok((name.clone(), *span)),
                    _ => Err(self.error(bn_catalog::text("frontend", "msg.expected_binding_name"))),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (name, _) = name_parts.first().cloned().ok_or_else(|| {
                self.error(bn_catalog::text("frontend", "msg.expected_binding_name"))
            })?;
            let additional_names = name_parts
                .iter()
                .skip(1)
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            let additional_name_spans = name_parts
                .iter()
                .skip(1)
                .map(|(_, span)| *span)
                .collect::<Vec<_>>();
            if self.keyword("CONST") && !additional_names.is_empty() {
                return Err(self.error("CONST accepts one binding name"));
            }
            let type_ref = self.type_reference(&line[as_index + 1..], true)?;
            if line.windows(2).any(|pair| matches!((&pair[0].kind, &pair[1].kind), (TokenKind::Keyword(word), TokenKind::Symbol(Symbol::LeftBracket)) if *word == "VOID")) { return Err(self.error("VOID cannot be used as a vector element type")); }
            let has_initializer = line
                .iter()
                .any(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)));
            let initializer_tokens = line
                .iter()
                .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
                .map(|index| &line[index + 1..]);
            let initializers = initializer_tokens
                .map(|tokens| self.expression_list(tokens))
                .transpose()?
                .unwrap_or_default();
            if has_initializer && initializers.is_empty() {
                return Err(self.error("expected expression"));
            }
            if !initializers.is_empty() && initializers.len() != additional_names.len() + 1 {
                return Err(self.error("initializer count must match binding count"));
            }
            let mut initializers = initializers
                .into_iter()
                .map(|initializer| float_literal_initializer(&type_ref, initializer));
            let initializer = initializers.next();
            let additional_initializers = initializers.collect();
            if self.keyword("CONST") && !has_initializer {
                return Err(self.error("CONST requires an initializer"));
            }
            Ok(Statement::Binding {
                constant: self.keyword("CONST"),
                visibility: None,
                is_static: false,
                name,
                additional_names,
                additional_name_spans,
                type_ref,
                initialized: has_initializer,
                initializer,
                additional_initializers,
                supplied: false,
                span,
            })
        } else if self.keyword("RETURN") {
            let value = if line.len() == 1 {
                None
            } else {
                Some(self.expression_in(&line[1..])?)
            };
            Ok(Statement::Return { value, span })
        } else if self.keyword("INPUT") {
            let comma = top_level_comma(line);
            let (prompt, target_tokens) = if let Some(comma) = comma {
                if comma <= 1 || comma + 1 >= line.len() {
                    return Err(self.error("INPUT prompt requires a target"));
                }
                (
                    Some(Box::new(self.expression_in(&line[1..comma])?)),
                    &line[comma + 1..],
                )
            } else {
                if line.len() < 2 {
                    return Err(self.error("INPUT requires a target or prompt and target"));
                }
                (None, &line[1..])
            };
            let target = self.expression_in(target_tokens)?;
            if !matches!(
                target.kind,
                ExpressionKind::Name { .. }
                    | ExpressionKind::Member { .. }
                    | ExpressionKind::Index { .. }
            ) {
                return Err(self.error("INPUT target must be assignable"));
            }
            Ok(Statement::Input {
                prompt,
                target,
                span,
            })
        } else if self.keyword("PRINT") || self.keyword("EPRINT") {
            let stream = if self.keyword("EPRINT") {
                bn_ir::OutputStream::Error
            } else {
                bn_ir::OutputStream::Standard
            };
            Ok(Statement::Print {
                values: self.expression_list(&line[1..])?,
                stream,
                span,
            })
        } else if self.keyword("RELEASE") {
            if line.len() == 1 {
                return Err(self.error("RELEASE requires an expression"));
            }
            Ok(Statement::Release {
                value: self.expression_in(&line[1..])?,
                span,
            })
        } else if self.keyword("STOP") {
            if line.len() == 1 {
                return Err(self.error("STOP requires an exit-code expression"));
            }
            Ok(Statement::Stop {
                code: self.expression_in(&line[1..])?,
                span,
            })
        } else if matches!(line.first().map(|token| &token.kind), Some(TokenKind::Keyword(word)) if matches!(*word, "IF" | "WHILE" | "REPEAT" | "FOR" | "EXIT" | "CONTINUE"))
        {
            if line.len() != 2
                || !matches!(&line[1].kind, TokenKind::Keyword(word) if matches!(*word, "FOR" | "WHILE" | "REPEAT"))
            {
                return Err(self.error("EXIT and CONTINUE must name FOR, WHILE, or REPEAT"));
            }
            Ok(Statement::Control {
                kind: text(&line[0]),
                target: text(&line[1]),
                span,
            })
        } else if Self::assignment_operator(line).is_some() {
            let operator = Self::assignment_operator(line).expect("assignment operator");
            if operator == 0 || operator + 1 == line.len() {
                return Err(self.error("assignment requires a target and expression"));
            }
            let target = self.expression_in(&line[..operator])?;
            if !matches!(
                target.kind,
                ExpressionKind::Name { .. }
                    | ExpressionKind::Member { .. }
                    | ExpressionKind::Index { .. }
            ) {
                return Err(
                    self.error("an assignment target must be an identifier, member, or index")
                );
            }
            Ok(Statement::assignment(
                target,
                text(&line[operator]),
                self.expression_in(&line[operator + 1..])?,
                span,
            ))
        } else {
            let expression = self.expression_in(line)?;
            if !matches!(
                expression.kind,
                ExpressionKind::Call { .. } | ExpressionKind::Await { .. }
            ) {
                return Err(self.error("expected a call statement"));
            }
            Ok(Statement::Call { expression, span })
        }
    }

    pub(crate) fn assignment_operator(tokens: &[Token]) -> Option<usize> {
        let mut depth = 0;
        tokens.iter().position(|token| match token.kind {
            TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => {
                depth += 1;
                false
            }
            TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => {
                depth -= 1;
                false
            }
            TokenKind::Symbol(
                Symbol::Assign
                | Symbol::PlusAssign
                | Symbol::MinusAssign
                | Symbol::StarAssign
                | Symbol::PowerAssign
                | Symbol::SlashAssign
                | Symbol::PercentAssign,
            ) => depth == 0,
            _ => false,
        })
    }

    pub(crate) fn expression_list(&self, tokens: &[Token]) -> Result<Vec<Expression>, Diagnostic> {
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let mut values = Vec::new();
        let mut start = 0;
        let mut depth = 0i32;
        for (index, token) in tokens.iter().enumerate() {
            match token.kind {
                TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => depth += 1,
                TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => depth -= 1,
                TokenKind::Symbol(Symbol::Comma) if depth == 0 => {
                    values.push(self.expression_in(&tokens[start..index])?);
                    start = index + 1;
                }
                _ => {}
            }
        }
        values.push(self.expression_in(&tokens[start..])?);
        Ok(values)
    }

    /// `LET [name AS type, ...] = expression` (0.6.5).
    fn destructuring_let(
        &self,
        line: &'a [Token],
        span: Span,
    ) -> Result<crate::ast::Statement, Diagnostic> {
        let mut depth = 1i32;
        let mut close = None;
        for (index, token) in line.iter().enumerate().skip(2) {
            match token.kind {
                TokenKind::Symbol(Symbol::LeftBracket | Symbol::LeftParen) => depth += 1,
                TokenKind::Symbol(Symbol::RightBracket | Symbol::RightParen) => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.destructuring_let_requires_a_closing_bracket",
            )));
        };
        if !matches!(
            line.get(close + 1).map(|token| &token.kind),
            Some(TokenKind::Symbol(Symbol::Assign))
        ) {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.destructuring_let_requires_an_initializer",
            )));
        }
        let source = self.expression_in(&line[close + 2..])?;
        let interior = &line[2..close];
        if interior.is_empty() {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.destructuring_let_requires_a_binding",
            )));
        }
        let mut bindings = Vec::new();
        let mut start = 0;
        let mut depth = 0i32;
        for (index, token) in interior.iter().enumerate() {
            match token.kind {
                TokenKind::Symbol(Symbol::LeftBracket | Symbol::LeftParen) => depth += 1,
                TokenKind::Symbol(Symbol::RightBracket | Symbol::RightParen) => depth -= 1,
                TokenKind::Symbol(Symbol::Comma) if depth == 0 => {
                    bindings.push(self.destructuring_binding(&interior[start..index])?);
                    start = index + 1;
                }
                _ => {}
            }
        }
        bindings.push(self.destructuring_binding(&interior[start..])?);
        Ok(crate::ast::Statement::Destructuring {
            bindings,
            source,
            span,
        })
    }

    fn destructuring_binding(
        &self,
        tokens: &[Token],
    ) -> Result<crate::ast::DestructuringBinding, Diagnostic> {
        let Some(Token {
            kind: TokenKind::Identifier(name),
            span: name_span,
        }) = tokens.first()
        else {
            return Err(self.error(bn_catalog::text("frontend", "msg.expected_binding_name")));
        };
        let type_ref = if matches!(tokens.get(1).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if *word == "AS")
        {
            if tokens.len() == 2 {
                return Err(self.error(bn_catalog::text("frontend", "msg.expected_type")));
            }
            Some(self.type_reference(&tokens[2..], true)?)
        } else if tokens.len() == 1 {
            None
        } else {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.destructuring_binding_is_a_name_or_a_name",
            )));
        };
        let end = tokens
            .last()
            .map_or(name_span.end(), |token| token.span.end());
        Ok(crate::ast::DestructuringBinding {
            name: name.clone(),
            type_ref,
            span: Span::new(name_span.start(), end),
        })
    }
}

/// The first comma of `line` outside every parenthesis and bracket.
fn top_level_comma(line: &[Token]) -> Option<usize> {
    let mut depth = 0i32;
    line.iter().position(|token| {
        match token.kind {
            TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => depth += 1,
            TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => depth -= 1,
            _ => {}
        }
        depth == 0 && matches!(token.kind, TokenKind::Symbol(Symbol::Comma))
    })
}
