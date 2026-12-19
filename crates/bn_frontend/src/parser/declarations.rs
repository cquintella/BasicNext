//! Program items: `IMPORT`, `CONST`, declarations and their headers.
#![allow(clippy::wildcard_imports)]
use super::*;

impl Parser<'_> {
    pub(crate) fn program(&mut self) -> Result<Program, Diagnostic> {
        let mut items = Vec::new();
        let mut saw_declaration = false;
        self.newlines();
        while !self.eof() {
            if self.keyword("IMPORT") || self.export_of("IMPORT") {
                if saw_declaration {
                    return Err(self.error("IMPORT declarations must precede all declarations"));
                }
                items.push(self.import()?);
            } else if self.keyword("CONST")
                || (self.keyword("EXPORT")
                    && matches!(
                        self.tokens.get(self.index + 1).map(|token| &token.kind),
                        Some(TokenKind::Keyword(word)) if *word == "CONST"
                    ))
            {
                items.push(self.constant()?);
                saw_declaration = true;
            } else {
                items.push(self.declaration()?);
                saw_declaration = true;
            }
            self.newlines();
        }
        Ok(Program {
            source_name: self.source_name.clone(),
            items,
        })
    }

    pub(crate) fn export_of(&self, word: &str) -> bool {
        self.keyword("EXPORT")
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(TokenKind::Keyword(next)) if *next == word
            )
    }

    pub(crate) fn import(&mut self) -> Result<Item, Diagnostic> {
        let start = self.peek().span.start();
        let exported = self.keyword("EXPORT");
        if exported {
            self.take();
        }
        self.expect_keyword("IMPORT")?;
        let first = self.path_part_name()?;
        if exported && first == bn_catalog::text("frontend", "msg.host_2") {
            return Err(self.error(bn_catalog::text(
                "frontend",
                "msg.export_import_re_exports_a_module_not_a",
            )));
        }
        let host_import = first == bn_catalog::text("frontend", "msg.host_2");
        let mut path = vec![first];
        if host_import || self.symbol(Symbol::Dot) {
            self.expect_symbol(Symbol::Dot)?;
            let capability = self.path_part_name()?;
            if host_import {
                require_host_capability_name(&capability).map_err(|message| self.error(message))?;
            }
            path.push(capability);
            while self.symbol(Symbol::Dot) {
                self.take();
                path.push(self.identifier_name()?);
            }
        }
        self.expect_keyword("AS")?;
        let alias = self.identifier_name()?;
        let end = self.newline()?;
        Ok(Item::Import {
            exported,
            path,
            alias,
            span: Span::new(start, end),
        })
    }

    pub(crate) fn constant(&mut self) -> Result<Item, Diagnostic> {
        let start = self.peek().span.start();
        let exported = self.keyword("EXPORT");
        if exported {
            self.take();
        }
        self.expect_keyword("CONST")?;
        let name = self.identifier_name()?;
        let line = self.line_tokens();
        let line_len = line.len();
        let assign = line
            .iter()
            .position(|token| matches!(token.kind, TokenKind::Symbol(Symbol::Assign)))
            .ok_or_else(|| self.error("CONST requires an initializer"))?;
        if assign + 1 >= line.len() {
            return Err(self.error("CONST requires an initializer"));
        }
        let mut initializer = negative_literal(self.expression_in(&line[assign + 1..])?);
        let type_ref = if assign > 0 {
            if !matches!(&line[0].kind, TokenKind::Keyword(word) if *word == "AS") {
                return Err(self.error("CONST requires AS before an explicit type"));
            }
            if assign == 1 {
                return Err(self.error("CONST requires a type and initializer"));
            }
            let type_ref = self.type_reference(&line[1..assign], false)?;
            initializer = float_literal_initializer(&type_ref, initializer);
            type_ref
        } else {
            type_references::inferred_constant_type(&initializer)?
        };
        self.index += line_len;
        let end = self.newline()?;
        if !matches!(initializer.kind, ExpressionKind::Literal(_)) {
            return Err(self.error("module constants require a literal initializer"));
        }
        Ok(Item::Constant {
            exported,
            name,
            type_ref,
            initializer,
            span: Span::new(start, end),
        })
    }

    pub(crate) fn path_part_name(&mut self) -> Result<String, Diagnostic> {
        if self.keyword(bn_catalog::text("frontend", "msg.host_2")) {
            self.take();
            Ok(bn_catalog::text("frontend", "msg.host_2").into())
        } else {
            self.identifier_name()
        }
    }

    pub(crate) fn declaration(&mut self) -> Result<Item, Diagnostic> {
        let start = self.peek().span.start();
        let exported = self.keyword("EXPORT");
        if exported {
            self.take();
        }
        let asynchronous = self.keyword("ASYNC");
        if asynchronous {
            self.take();
        }
        let kind = if self.keyword("FUNCTION") {
            DeclarationKind::Function
        } else if self.keyword("CLASS") {
            DeclarationKind::Class
        } else if self.keyword("STRUCT") {
            DeclarationKind::Struct
        } else if self.keyword("INTERFACE") {
            DeclarationKind::Interface
        } else {
            return Err(self.error("expected IMPORT or a top-level declaration"));
        };
        if asynchronous && kind != DeclarationKind::Function {
            return Err(self.error("ASYNC can only modify FUNCTION declarations"));
        }
        self.take();
        let name = self.identifier_name()?;
        let base_class = if kind == DeclarationKind::Class {
            self.base_class()?
        } else {
            None
        };
        let interfaces = if kind == DeclarationKind::Class {
            self.implemented_interfaces()?
        } else {
            Vec::new()
        };
        let signature = if kind == DeclarationKind::Function {
            Some(self.function_signature()?)
        } else {
            None
        };
        if kind != DeclarationKind::Function
            && (kind != DeclarationKind::Class && !self.line_tokens().is_empty()
                || kind == DeclarationKind::Class && !Self::valid_class_header(self.line_tokens()))
        {
            return Err(self.error("unexpected token after declaration name"));
        }
        self.consume_to_newline()?;
        let (bodyless, end, statements) =
            if kind == DeclarationKind::Function && self.is_bodyless_top_level_function() {
                (true, self.previous().span.end(), Vec::new())
            } else {
                let (end, statements) = self.block(kind.end_word())?;
                (false, end, statements)
            };
        Ok(Item::Declaration {
            exported,
            asynchronous,
            bodyless,
            kind,
            name,
            base_class,
            interfaces,
            signature,
            statements,
            span: Span::new(start, end),
        })
    }

    fn is_bodyless_top_level_function(&self) -> bool {
        let mut cursor = self.index;
        while matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            cursor += 1;
        }
        let Some(first) = self.tokens.get(cursor) else {
            return true;
        };
        match &first.kind {
            TokenKind::Eof => true,
            TokenKind::Keyword(word) if *word == "END" => !matches!(
                self.tokens.get(cursor + 1).map(|token| &token.kind),
                Some(TokenKind::Keyword(next)) if *next == "FUNCTION"
            ),
            TokenKind::Keyword(word)
                if matches!(
                    *word,
                    "EXPORT" | "CLASS" | "STRUCT" | "INTERFACE" | "FUNCTION"
                ) =>
            {
                true
            }
            TokenKind::Keyword(word)
                if *word == "ASYNC"
                    && matches!(
                        self.tokens.get(cursor + 1).map(|token| &token.kind),
                        Some(TokenKind::Keyword(next)) if *next == "FUNCTION"
                    ) =>
            {
                true
            }
            TokenKind::Keyword(word) if *word == "CONST" => {
                !self.has_matching_end_function_at_top_level(cursor)
            }
            _ => false,
        }
    }

    fn has_matching_end_function_at_top_level(&self, mut cursor: usize) -> bool {
        while let Some(token) = self.tokens.get(cursor) {
            match &token.kind {
                TokenKind::Eof => return false,
                TokenKind::Keyword(word) if *word == "END" => {
                    if matches!(
                        self.tokens.get(cursor + 1).map(|next| &next.kind),
                        Some(TokenKind::Keyword(next)) if *next == "FUNCTION"
                    ) {
                        return true;
                    }
                }
                TokenKind::Keyword(word)
                    if matches!(
                        *word,
                        "EXPORT" | "CLASS" | "STRUCT" | "INTERFACE" | "FUNCTION"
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

    pub(crate) fn base_class(&self) -> Result<Option<crate::ast::TypeReference>, Diagnostic> {
        let line = self.line_tokens();
        let Some(extends) = line.iter().position(
            |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "EXTENDS"),
        ) else {
            return Ok(None);
        };
        let end = line[extends + 1..]
            .iter()
            .position(
                |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "IMPLEMENTS"),
            )
            .map_or(line.len(), |offset| extends + 1 + offset);
        if extends + 1 == end {
            return Err(self.error("EXTENDS requires a class name"));
        }
        Ok(Some(self.type_reference(&line[extends + 1..end], false)?))
    }

    pub(crate) fn implemented_interfaces(&self) -> Result<Vec<String>, Diagnostic> {
        let line = self.line_tokens();
        let Some(implements) = line.iter().position(
            |token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "IMPLEMENTS"),
        ) else {
            return Ok(Vec::new());
        };
        let mut interfaces = Vec::new();
        let mut index = implements + 1;
        while index < line.len() {
            let TokenKind::Identifier(name) = &line[index].kind else {
                return Err(self.error("expected interface name after IMPLEMENTS"));
            };
            let mut interface = name.clone();
            index += 1;
            while matches!(
                line.get(index).map(|token| &token.kind),
                Some(TokenKind::Symbol(Symbol::Dot))
            ) {
                index += 1;
                let Some(Token {
                    kind: TokenKind::Identifier(name),
                    ..
                }) = line.get(index)
                else {
                    return Err(self.error("expected interface name after '.'"));
                };
                interface.push('.');
                interface.push_str(name);
                index += 1;
            }
            interfaces.push(interface);
            if index == line.len() {
                break;
            }
            if !matches!(line[index].kind, TokenKind::Symbol(Symbol::Comma)) {
                return Err(self.error("expected ',' between interface names"));
            }
            index += 1;
        }
        if interfaces.is_empty() {
            return Err(self.error("IMPLEMENTS requires an interface name"));
        }
        Ok(interfaces)
    }

    pub(crate) fn valid_class_header(tokens: &[Token]) -> bool {
        let mut index = 0;
        let named_type = |index: &mut usize| {
            if !matches!(
                tokens.get(*index).map(|token| &token.kind),
                Some(TokenKind::Identifier(_))
            ) {
                return false;
            }
            *index += 1;
            while matches!(
                tokens.get(*index).map(|token| &token.kind),
                Some(TokenKind::Symbol(Symbol::Dot))
            ) {
                *index += 1;
                if !matches!(
                    tokens.get(*index).map(|token| &token.kind),
                    Some(TokenKind::Identifier(_))
                ) {
                    return false;
                }
                *index += 1;
            }
            true
        };
        let base_class_type = |index: &mut usize| {
            if matches!(
                tokens.get(*index).map(|token| &token.kind),
                Some(TokenKind::Keyword(word)) if *word == bn_catalog::text("frontend", "msg.host_2")
            ) {
                *index += 1;
                if !matches!(
                    tokens.get(*index).map(|token| &token.kind),
                    Some(TokenKind::Symbol(Symbol::Dot))
                ) {
                    return false;
                }
                *index += 1;
                if !matches!(
                    tokens.get(*index).map(|token| &token.kind),
                    Some(TokenKind::Identifier(_))
                ) {
                    return false;
                }
                *index += 1;
                return true;
            }
            named_type(index)
        };
        if matches!(tokens.get(index).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if *word == "EXTENDS")
        {
            index += 1;
            if !base_class_type(&mut index) {
                return false;
            }
        }
        if matches!(tokens.get(index).map(|token| &token.kind), Some(TokenKind::Keyword(word)) if *word == "IMPLEMENTS")
        {
            index += 1;
            if !named_type(&mut index) {
                return false;
            }
            while matches!(
                tokens.get(index).map(|token| &token.kind),
                Some(TokenKind::Symbol(Symbol::Comma))
            ) {
                index += 1;
                if !named_type(&mut index) {
                    return false;
                }
            }
        }
        index == tokens.len()
    }
}
