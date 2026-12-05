//! Type references and vector dimensions.
#![allow(clippy::wildcard_imports)]
use super::*;

impl Parser<'_> {
    pub(crate) fn type_reference(
        &self,
        tokens: &[Token],
        allow_expression_dimensions: bool,
    ) -> Result<crate::ast::TypeReference, Diagnostic> {
        let mut alternatives = Vec::new();
        let mut start = 0;
        let end = tokens
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
            .unwrap_or(tokens.len());
        for index in (0..end).chain(std::iter::once(end)) {
            if index != end
                && !matches!(&tokens[index].kind, TokenKind::Keyword(word) if word == "OR")
            {
                continue;
            }
            let part = &tokens[start..index];
            if let Some(first) = part.first() {
                let name = text(first);
                let dimensions = if matches!(name.as_str(), "POINTER" | "FUNCTION") {
                    Vec::new()
                } else {
                    self.vector_dimensions(part, allow_expression_dimensions)?
                };
                alternatives.push(crate::ast::TypeAtom {
                    name,
                    parts: part.iter().skip(1).map(text).collect(),
                    dimensions,
                    span: Span {
                        start: first.span.start,
                        end: part.last().expect("non-empty type part").span.end,
                    },
                });
            }
            start = index + 1;
        }
        let span = alternatives
            .first()
            .map_or(self.peek().span, |atom| crate::source::Span {
                start: atom.span.start,
                end: alternatives
                    .last()
                    .expect("non-empty alternatives")
                    .span
                    .end,
            });
        Ok(crate::ast::TypeReference { alternatives, span })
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
            let span = Span {
                start: tokens[open].span.start,
                end: tokens[index].span.end,
            };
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
