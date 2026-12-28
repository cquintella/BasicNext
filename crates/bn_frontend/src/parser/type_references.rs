//! Type references and vector dimensions.
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::type_syntax::{grouped_function, type_parts};

impl Parser<'_> {
    pub(crate) fn type_reference(
        &self,
        tokens: &[Token],
        allow_expression_dimensions: bool,
    ) -> Result<crate::ast::TypeReference, Diagnostic> {
        let mut alternatives = Vec::new();
        let end = tokens
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
            .unwrap_or(tokens.len());
        self.separated_types(&tokens[..end])?;
        let words: Vec<_> = tokens[..end].iter().map(text).collect();
        for range in type_parts(&words, "OR") {
            let part = &tokens[range.clone()];
            let mut names = &words[range];
            let Some(first) = part.first() else { continue };
            if names.first().is_some_and(|word| word == "LeftParen") {
                names = grouped_function(names).ok_or_else(|| {
                    self.error(bn_catalog::text(
                        "frontend",
                        "msg.expected_parenthesized_function_type",
                    ))
                })?;
            }
            let name = names[0].clone();
            let dimensions = if matches!(name.as_str(), "POINTER" | "FUNCTION") {
                Vec::new()
            } else {
                self.vector_dimensions(part, allow_expression_dimensions)?
            };
            alternatives.push(crate::ast::TypeAtom {
                name,
                parts: names[1..].to_vec(),
                dimensions,
                span: Span::new(
                    first.span.start(),
                    part.last().expect("non-empty type part").span.end(),
                ),
            });
        }
        let span = alternatives.first().map_or(self.peek().span, |atom| {
            crate::source::Span::new(
                atom.span.start(),
                alternatives
                    .last()
                    .expect("non-empty alternatives")
                    .span
                    .end(),
            )
        });
        Ok(crate::ast::TypeReference { alternatives, span })
    }

    /// An `OR` and the comma of a `FUNCTION` type each stand between two types.
    fn separated_types(&self, tokens: &[Token]) -> Result<(), Diagnostic> {
        let separates = |token: &Token| {
            matches!(
                token.kind,
                TokenKind::Keyword("OR") | TokenKind::Symbol(Symbol::Comma)
            )
        };
        for (index, _) in tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| separates(token))
        {
            let before = index.checked_sub(1).and_then(|before| tokens.get(before));
            let missing_before = before.is_none_or(|token| {
                separates(token) || matches!(token.kind, TokenKind::Symbol(Symbol::LeftParen))
            });
            let missing_after = tokens.get(index + 1).is_none_or(|token| {
                separates(token) || matches!(token.kind, TokenKind::Symbol(Symbol::RightParen))
            });
            if missing_before || missing_after {
                return Err(self.error(bn_catalog::text(
                    "frontend",
                    "msg.type_separator_needs_two_types",
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn vector_dimensions(
        &self,
        tokens: &[Token],
        allow_expressions: bool,
    ) -> Result<Vec<crate::ast::VectorDimension>, Diagnostic> {
        let mut dimensions = Vec::new();
        let mut index = 0;
        while index < tokens.len() {
            if !matches!(tokens[index].kind, TokenKind::Symbol(Symbol::LeftBracket)) {
                index += 1;
                continue;
            }
            let open = index;
            let mut depth = 1_u32;
            index += 1;
            let content_start = index;
            while index < tokens.len() && depth != 0 {
                match tokens[index].kind {
                    TokenKind::Symbol(Symbol::LeftBracket) => depth += 1,
                    TokenKind::Symbol(Symbol::RightBracket) => depth -= 1,
                    _ => {}
                }
                if depth != 0 {
                    index += 1;
                }
            }
            if depth != 0 {
                return Err(self.error("expected ']' in vector type"));
            }
            let content = &tokens[content_start..index];
            let span = Span::new(tokens[open].span.start(), tokens[index].span.end());
            match content {
                [] => {}
                [
                    Token {
                        kind: TokenKind::Integer(value),
                        ..
                    },
                ] => dimensions.push(crate::ast::VectorDimension::Literal {
                    value: value.clone(),
                    span,
                }),
                _ if allow_expressions => dimensions.push(crate::ast::VectorDimension::Expression(
                    self.expression_in(content)?,
                )),
                _ => {
                    return Err(self.error(
                        "vector dimensions in signatures and fields require an integer literal",
                    ));
                }
            }
            index += 1;
        }
        Ok(dimensions)
    }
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
