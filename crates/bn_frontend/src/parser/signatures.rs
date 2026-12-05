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
            .map_or(self.peek().span.start, |token| token.span.start);
        let mut parentheses = 0_i32;
        let close = line
            .iter()
            .enumerate()
            .find_map(|(index, token)| {
                match token.kind {
                    TokenKind::Symbol(Symbol::LeftParen) => parentheses += 1,
                    TokenKind::Symbol(Symbol::RightParen) => {
                        parentheses -= 1;
                        if parentheses == 0 {
                            return Some(index);
                        }
                    }
                    _ => {}
                }
                None
            })
            .ok_or_else(|| self.error("expected ')' in function declaration"))?;
        let as_index = line
            .iter()
            .enumerate()
            .skip(close + 1)
            .find_map(|(index, token)| {
                matches!(&token.kind, TokenKind::Keyword(word) if word == "AS").then_some(index)
            })
            .ok_or_else(|| self.error("expected AS return type in function declaration"))?;
        let mut parameters = Vec::new();
        if matches!(
            line.get(close.saturating_sub(1)).map(|token| &token.kind),
            Some(TokenKind::Symbol(Symbol::Comma))
        ) {
            return Err(self.error("trailing comma in FUNCTION parameters"));
        }
        let mut index = 1;
        while index < close {
            if matches!(line[index].kind, TokenKind::Symbol(Symbol::Comma)) {
                index += 1;
                continue;
            }
            let name = match &line[index].kind {
                TokenKind::Identifier(name) => name.clone(),
                _ => return Err(self.error("expected parameter name")),
            };
            let parameter_start = line[index].span.start;
            index += 1;
            if !matches!(&line.get(index).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if word == "AS")
            {
                return Err(self.error("expected AS in parameter"));
            }
            index += 1;
            let mut nested = 0_i32;
            let type_end = line[index..close]
                .iter()
                .enumerate()
                .find_map(|(offset, token)| {
                    match token.kind {
                        TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => nested += 1,
                        TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) => nested -= 1,
                        TokenKind::Symbol(Symbol::Comma) if nested == 0 => {
                            return Some(index + offset);
                        }
                        _ => {}
                    }
                    None
                })
                .unwrap_or(close);
            let type_ref = self.type_reference(&line[index..type_end], false)?;
            let end = type_ref.span.end;
            parameters.push(crate::ast::Parameter {
                name,
                type_ref,
                span: Span {
                    start: parameter_start,
                    end,
                },
            });
            index = type_end;
        }
        let return_type = self.type_reference(&line[as_index + 1..], false)?;
        Ok(crate::ast::FunctionSignature {
            parameters,
            span: Span {
                start,
                end: return_type.span.end,
            },
            return_type,
        })
    }

    pub(crate) fn member_function_signature(
        &self,
    ) -> Result<Option<crate::ast::FunctionSignature>, Diagnostic> {
        let line = self.line_tokens();
        let function = line
            .iter()
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "FUNCTION"))
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        if matches!(line.get(function + 1).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if matches!(word.as_str(), "CONSTRUCTOR" | "DESTRUCTOR"))
        {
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
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "FUNCTION"))
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        let header = &line[function + 2..];
        let close = header
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::RightParen)))
            .ok_or_else(|| self.error("expected ')' in function declaration"))?;
        let mut parameters = Vec::new();
        let mut index = 1;
        while index < close {
            if matches!(header[index].kind, TokenKind::Symbol(Symbol::Comma)) {
                index += 1;
                continue;
            }
            let name = match &header[index].kind {
                TokenKind::Identifier(name) => name.clone(),
                _ => return Err(self.error("expected parameter name")),
            };
            let start = header[index].span.start;
            index += 1;
            if !matches!(&header.get(index).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if word == "AS")
            {
                return Err(self.error("expected AS in parameter"));
            }
            index += 1;
            let type_end = header[index..close]
                .iter()
                .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Comma)))
                .map_or(close, |offset| index + offset);
            let type_ref = self.type_reference(&header[index..type_end], false)?;
            parameters.push(crate::ast::Parameter {
                name,
                span: Span {
                    start,
                    end: type_ref.span.end,
                },
                type_ref,
            });
            index = type_end;
        }
        Ok(parameters)
    }

    /// `OVERRIDE` is accepted only immediately before `FUNCTION`
    /// (`PUBLIC OVERRIDE FUNCTION Name…`).
    pub(crate) fn override_modifier(&self) -> Result<bool, Diagnostic> {
        let line = self.line_tokens();
        let Some(position) = line.iter().position(
            |token| matches!(&token.kind, TokenKind::Keyword(word) if word == "OVERRIDE"),
        ) else {
            return Ok(false);
        };
        let before_function = matches!(
            line.get(position + 1).map(|token| &token.kind),
            Some(TokenKind::Keyword(word)) if word == "FUNCTION"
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
            TokenKind::Keyword(word) if word == "PUBLIC" => Some(crate::ast::Visibility::Public),
            TokenKind::Keyword(word) if word == "PRIVATE" => Some(crate::ast::Visibility::Private),
            TokenKind::Keyword(word) if word == "PROTECTED" => {
                Some(crate::ast::Visibility::Protected)
            }
            _ => None,
        });
        let is_static = line
            .iter()
            .any(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "STATIC"));
        (visibility, is_static)
    }

    pub(crate) fn member_function_name(&self) -> Result<String, Diagnostic> {
        let line = self.line_tokens();
        let function = line
            .iter()
            .position(|token| matches!(&token.kind, TokenKind::Keyword(word) if word == "FUNCTION"))
            .ok_or_else(|| self.error("expected FUNCTION"))?;
        match &line
            .get(function + 1)
            .ok_or_else(|| self.error("expected function name"))?
            .kind
        {
            TokenKind::Identifier(name) => Ok(name.clone()),
            TokenKind::Keyword(name) if matches!(name.as_str(), "CONSTRUCTOR" | "DESTRUCTOR") => {
                Ok(name.clone())
            }
            _ => Err(self.error("expected function name")),
        }
    }

    pub(crate) fn function_member_start(&self) -> bool {
        let mut offset = 0;
        while matches!(self.tokens.get(self.index + offset).map(|token| &token.kind),
            Some(TokenKind::Keyword(word)) if matches!(word.as_str(), "PUBLIC" | "PRIVATE" | "PROTECTED" | "STATIC" | "OVERRIDE"))
        {
            offset += 1;
        }
        matches!(self.tokens.get(self.index + offset).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if word == "FUNCTION")
    }
}
