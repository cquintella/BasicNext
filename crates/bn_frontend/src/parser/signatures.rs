//! Function signatures, parameters and member modifiers.
#![allow(clippy::wildcard_imports)]
use super::*;

impl Parser<'_> {
    pub(crate) fn function_signature(&self) -> Result<crate::ast::FunctionSignature, Diagnostic> {
        self.function_signature_from(self.line_tokens())
    }

    pub(crate) fn function_signature_from(
        &self,
        line: &[Token],
    ) -> Result<crate::ast::FunctionSignature, Diagnostic> {
        let start = line
            .first()
            .map_or(self.peek().span.start(), |token| token.span.start());
        let (parameters, close) = self.parameter_list(line)?;
        let as_index = line
            .iter()
            .enumerate()
            .skip(close + 1)
            .find_map(|(index, token)| {
                matches!(&token.kind, TokenKind::Keyword(word) if *word == "AS").then_some(index)
            })
            .ok_or_else(|| self.error("expected AS return type in function declaration"))?;
        let return_type =
            self.type_reference(&line[as_index + 1..], type_references::TypeContext::Return)?;
        Ok(crate::ast::FunctionSignature {
            parameters,
            span: Span::new(start, return_type.span.end()),
            return_type,
        })
    }

    pub(crate) fn member_function_signature(
        &self,
    ) -> Result<Option<crate::ast::FunctionSignature>, Diagnostic> {
        let line = self.line_tokens();
        let function = line
            .iter()
            .position(
                |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "FUNCTION"),
            )
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        if let Some(TokenKind::Keyword(word)) = line.get(function + 1).map(|token| &token.kind)
            && matches!(*word, "CONSTRUCTOR" | "DESTRUCTOR")
        {
            let header = &line[function + 2..];
            let (_, close) = self.parameter_list(header)?;
            if let Some(trailing) = header.get(close + 1) {
                let message = if matches!(trailing.kind, TokenKind::Keyword("AS")) {
                    bn_catalog::fill(
                        "frontend",
                        "parser.signature.special_member_return_type",
                        &[("member", word)],
                    )
                } else {
                    bn_catalog::fill(
                        "frontend",
                        "parser.signature.unexpected_trailing_token",
                        &[("member", word)],
                    )
                };
                return Err(Self::error_at(message, trailing.span));
            }
            Ok(None)
        } else {
            self.function_signature_from(&line[function + 2..])
                .map(Some)
        }
    }

    pub(crate) fn member_function_parameters(
        &self,
    ) -> Result<Vec<crate::ast::Parameter>, Diagnostic> {
        let line = self.line_tokens();
        let function = line
            .iter()
            .position(
                |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "FUNCTION"),
            )
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        self.parameter_list(&line[function + 2..])
            .map(|(parameters, _)| parameters)
    }

    /// The parameters of `header`, the tokens from the `(` that opens the list,
    /// and the index of the `)` that closes it. A type may have parentheses,
    /// brackets and commas of its own: `f AS FUNCTION(INTEGER, INTEGER) AS INTEGER`.
    fn parameter_list(
        &self,
        header: &[Token],
    ) -> Result<(Vec<crate::ast::Parameter>, usize), Diagnostic> {
        if !matches!(
            header.first().map(|token| &token.kind),
            Some(TokenKind::Symbol(Symbol::LeftParen))
        ) {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "parser.signature.open_parenthesis",
            )));
        }
        let unclosed = || self.error("expected ')' in function declaration");
        // What closes each list, type or dimension that is open.
        let mut open = Vec::new();
        let mut commas = Vec::new();
        let mut close = None;
        for (index, token) in header.iter().enumerate() {
            match token.kind {
                TokenKind::Symbol(Symbol::LeftParen) => open.push(Symbol::RightParen),
                TokenKind::Symbol(Symbol::LeftBracket) => open.push(Symbol::RightBracket),
                TokenKind::Symbol(symbol @ (Symbol::RightParen | Symbol::RightBracket)) => {
                    if open.pop() != Some(symbol) {
                        return Err(unclosed());
                    }
                    if open.is_empty() {
                        close = Some(index);
                        break;
                    }
                }
                TokenKind::Symbol(Symbol::Comma) if open.len() == 1 => commas.push(index),
                _ => {}
            }
        }
        let close = close.ok_or_else(unclosed)?;
        if close <= 1 {
            return Ok((Vec::new(), close));
        }
        if commas.last() == Some(&(close - 1)) {
            return Err(self.error("trailing comma in FUNCTION parameters"));
        }
        let mut parameters = Vec::with_capacity(commas.len() + 1);
        let mut start = 1;
        for end in commas.into_iter().chain(std::iter::once(close)) {
            parameters.push(self.parameter(&header[start..end])?);
            start = end + 1;
        }
        Ok((parameters, close))
    }

    /// One parameter, `name AS type`.
    fn parameter(&self, tokens: &[Token]) -> Result<crate::ast::Parameter, Diagnostic> {
        let Some((
            Token {
                kind: TokenKind::Identifier(name),
                span,
            },
            rest,
        )) = tokens.split_first()
        else {
            return Err(self.error("expected parameter name"));
        };
        let Some((
            Token {
                kind: TokenKind::Keyword("AS"),
                ..
            },
            declared,
        )) = rest.split_first()
        else {
            return Err(self.error("expected AS in parameter"));
        };
        let type_ref = self.type_reference(declared, type_references::TypeContext::Parameter)?;
        Ok(crate::ast::Parameter {
            name: name.clone(),
            span: Span::new(span.start(), type_ref.span.end()),
            type_ref,
        })
    }

    /// `OVERRIDE` is accepted only immediately before `FUNCTION`
    /// (`PUBLIC OVERRIDE FUNCTION Name…`).
    pub(crate) fn override_modifier(&self) -> Result<bool, Diagnostic> {
        let line = self.line_tokens();
        let Some(position) = line.iter().position(
            |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "OVERRIDE"),
        ) else {
            return Ok(false);
        };
        let before_function = matches!(
            line.get(position + 1).map(|token| &token.kind),
            Some(TokenKind::Keyword(word)) if *word == "FUNCTION"
        );
        if before_function {
            Ok(true)
        } else {
            Err(self.error("OVERRIDE immediately before FUNCTION (PUBLIC OVERRIDE FUNCTION Name)"))
        }
    }

    pub(crate) fn member_modifiers(&self) -> (Option<crate::ast::Visibility>, bool) {
        let line = self.line_tokens();
        let visibility = line.iter().find_map(|token| match &token.kind {
            TokenKind::Keyword(word) if *word == "PUBLIC" => Some(crate::ast::Visibility::Public),
            TokenKind::Keyword(word) if *word == "PRIVATE" => Some(crate::ast::Visibility::Private),
            TokenKind::Keyword(word) if *word == "PROTECTED" => {
                Some(crate::ast::Visibility::Protected)
            }
            _ => None,
        });
        let is_static = line
            .iter()
            .any(|token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "STATIC"));
        (visibility, is_static)
    }

    pub(crate) fn member_function_name(&self) -> Result<String, Diagnostic> {
        let line = self.line_tokens();
        let function = line
            .iter()
            .position(
                |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "FUNCTION"),
            )
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        match &line
            .get(function + 1)
            .ok_or_else(|| self.error("expected function name"))?
            .kind
        {
            TokenKind::Identifier(name) => Ok(name.clone()),
            TokenKind::Keyword(name) if matches!(*name, "CONSTRUCTOR" | "DESTRUCTOR") => {
                Ok((*name).to_string())
            }
            _ => Err(self.error("expected function name")),
        }
    }

    /// Refuses `ASYNC` among the modifiers before `FUNCTION`: a task function
    /// is a plain `FUNCTION`, and the call `ASYNC(Name, ...)` makes the task.
    pub(crate) fn refuse_async_modifier(&self) -> Result<(), Diagnostic> {
        let mut modifier = None;
        for token in &self.tokens[self.index..] {
            let TokenKind::Keyword(word) = &token.kind else {
                break;
            };
            match *word {
                "ASYNC" => modifier = modifier.or(Some(token.span)),
                "EXPORT" | "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE" => {}
                "FUNCTION" => {
                    return modifier.map_or(Ok(()), |span| {
                        Err(Self::error_at(
                            bn_catalog::text("frontend", "msg.async_modifier"),
                            span,
                        ))
                    });
                }
                _ => break,
            }
        }
        Ok(())
    }

    pub(crate) fn function_member_start(&self) -> bool {
        let mut offset = 0;
        while matches!(self.tokens.get(self.index + offset).map(|token| &token.kind),
            Some(TokenKind::Keyword(word)) if matches!(*word, "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE"))
        {
            offset += 1;
        }
        matches!(self.tokens.get(self.index + offset).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if *word == "FUNCTION")
    }
}
