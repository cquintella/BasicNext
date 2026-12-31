// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared Rust EBNF ambiguity checker for `basicnext/language/0.7/0.7.ebnf`.

pub mod cfg;
pub mod earley;
pub mod ebnf;
pub mod lr;
pub mod sentences;

use std::{fs, path::Path};

use bn_frontend::{
    lexer::lex,
    source::SourceFile,
    token::{Symbol, Token, TokenKind, reserved_words, special_float_literals},
};

use self::{
    cfg::{Cfg, LexTerm, Terminal},
    earley::{ParseCount, parse_count},
    ebnf::EbnfGrammar,
};

/// Loads `basicnext/language/0.7/0.7.ebnf` directly from disk and compiles its
/// syntax rules from `source-file` into a BNF CFG.
///
/// # Errors
///
/// Returns an error if the EBNF file cannot be read, parsed, or compiled.
pub fn load_normative_cfg(workspace_root: &Path) -> Result<(EbnfGrammar, Cfg), String> {
    let path = workspace_root.join("language/0.7/0.7.ebnf");
    let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let grammar = EbnfGrammar::parse(&source)?;
    let cfg = Cfg::from_ebnf(
        &grammar,
        "source-file",
        reserved_words(),
        special_float_literals(),
    )?;
    Ok((grammar, cfg))
}

/// Maps `bn_frontend::token::Symbol` to its exact quoted EBNF spelling.
#[must_use]
pub const fn symbol_spelling(symbol: Symbol) -> &'static str {
    match symbol {
        Symbol::Assign | Symbol::Equal => "=",
        Symbol::NotEqual => "<>",
        Symbol::Less => "<",
        Symbol::LessEqual => "<=",
        Symbol::Greater => ">",
        Symbol::GreaterEqual => ">=",
        Symbol::Plus => "+",
        Symbol::Minus => "-",
        Symbol::Star => "*",
        Symbol::Power => "**",
        Symbol::Slash => "/",
        Symbol::Percent => "%",
        Symbol::PlusAssign => "+=",
        Symbol::MinusAssign => "-=",
        Symbol::Increment => "++",
        Symbol::Decrement => "--",
        Symbol::StarAssign => "*=",
        Symbol::PowerAssign => "**=",
        Symbol::SlashAssign => "/=",
        Symbol::PercentAssign => "%=",
        Symbol::LeftParen => "(",
        Symbol::RightParen => ")",
        Symbol::LeftBracket => "[",
        Symbol::RightBracket => "]",
        Symbol::Comma => ",",
        Symbol::Colon => ":",
        Symbol::Dot => ".",
    }
}

/// Maps lexer tokens produced by `bn_frontend::lexer::lex` to CFG terminal IDs.
///
/// # Errors
///
/// Returns an error when a token has no matching terminal in `cfg`.
pub fn map_tokens(cfg: &Cfg, tokens: &[Token]) -> Result<Vec<usize>, String> {
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        let term = match &token.kind {
            TokenKind::Keyword(word) | TokenKind::Special(word) => {
                Terminal::Literal((*word).to_owned())
            }
            TokenKind::Symbol(sym) => Terminal::Literal(symbol_spelling(*sym).to_owned()),
            TokenKind::Identifier(name) => {
                if cfg.contextual_identifiers.contains(name) {
                    Terminal::Literal(name.clone())
                } else {
                    Terminal::Lex(LexTerm::Ident)
                }
            }
            TokenKind::Integer(_) => Terminal::Lex(LexTerm::IntegerLiteral),
            TokenKind::Float(_) => Terminal::Lex(LexTerm::FloatingLiteral),
            TokenKind::String(_) => Terminal::Lex(LexTerm::StringLiteral),
            TokenKind::Newline => Terminal::Lex(LexTerm::Newline),
            TokenKind::Eof => Terminal::Lex(LexTerm::Eof),
        };
        let Some(&tid) = cfg.term_ids.get(&term) else {
            return Err(format!(
                "token {:?} at {:?} has no terminal in 0.7.ebnf",
                token.kind, token.span
            ));
        };
        out.push(tid);
    }
    Ok(out)
}

/// Lexes a snippet and counts its derivations under `start_rule` (stripping trailing
/// `NEWLINE` and `EOF` unless `start_rule == "source-file"` or `"statement"`).
///
/// # Errors
///
/// Returns an error if lexing fails, `start_rule` is unknown, or a token is unmapped.
pub fn check_snippet(cfg: &Cfg, start_rule: &str, source: &str) -> Result<ParseCount, String> {
    let Some(&start_nt) = cfg.nt_ids.get(start_rule) else {
        return Err(format!("unknown nonterminal `{start_rule}`"));
    };
    let file = SourceFile::new("<snippet>", source);
    let mut tokens = lex(&file).map_err(|d| format!("lex error: {}", d.message))?;
    if start_rule != "source-file" {
        if matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Eof)) {
            tokens.pop();
        }
        if start_rule != "statement"
            && matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Newline))
        {
            tokens.pop();
        }
    }
    let mapped = map_tokens(cfg, &tokens)?;
    Ok(parse_count(cfg, start_nt, &mapped))
}
