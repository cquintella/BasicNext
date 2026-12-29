// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Direct ISO 14977-style EBNF parser for `basicnext/language/0.7/0.7.ebnf`.

use std::collections::BTreeMap;

/// A single EBNF production (`name = expr ;`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EbnfRule {
    pub name: String,
    pub expr: EbnfExpr,
    pub line: usize,
}

/// Expression node inside an EBNF rule right-hand side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EbnfExpr {
    /// Ordered alternatives (`a | b | c`).
    Alt(Vec<Self>),
    /// Concatenation (`a b c`).
    Seq(Vec<Self>),
    /// Optional (`[ expr ]`).
    Opt(Box<Self>),
    /// Zero-or-more repetition (`{ expr }`).
    Rep(Box<Self>),
    /// Quoted terminal (`"IF"`, `"("`, `'\\'`).
    Terminal(String),
    /// Nonterminal reference (`statement-block`, `NEWLINE`).
    Nonterminal(String),
    /// Character range (`"A"…"Z"`), lexical section only.
    Range(String, String),
    /// Special sequence (`? ... ?`), lexical section only.
    Special(String),
}

/// Parsed EBNF document preserving declaration order and lookup by name.
#[derive(Clone, Debug)]
pub struct EbnfGrammar {
    pub rules: Vec<EbnfRule>,
    pub by_name: BTreeMap<String, usize>,
}

impl EbnfGrammar {
    /// Parses an ISO 14977-style EBNF file directly from source text.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message with line number when the EBNF text is
    /// malformed or defines a duplicate production name.
    pub fn parse(source: &str) -> Result<Self, String> {
        let tokens = tokenize(source)?;
        let mut parser = Parser {
            tokens: &tokens,
            pos: 0,
        };
        let mut rules = Vec::new();
        let mut by_name = BTreeMap::new();
        while !parser.at_eof() {
            let rule = parser.parse_rule()?;
            if by_name.contains_key(&rule.name) {
                return Err(format!(
                    "line {}: duplicate EBNF rule `{}`",
                    rule.line, rule.name
                ));
            }
            let index = rules.len();
            by_name.insert(rule.name.clone(), index);
            rules.push(rule);
        }
        Ok(Self { rules, by_name })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident(String),
    Quoted(String),
    Special(String),
    Equals,
    Semicolon,
    Pipe,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Ellipsis,
    Eof,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: TokKind,
    line: usize,
}

fn skip_comment(chars: &[char], index: &mut usize, line: &mut usize) -> Result<(), String> {
    let start_line = *line;
    *index += 2;
    let mut depth = 1usize;
    while *index < chars.len() && depth > 0 {
        if chars[*index] == '\n' {
            *line += 1;
            *index += 1;
        } else if chars[*index] == '(' && *index + 1 < chars.len() && chars[*index + 1] == '*' {
            depth += 1;
            *index += 2;
        } else if chars[*index] == '*' && *index + 1 < chars.len() && chars[*index + 1] == ')' {
            depth -= 1;
            *index += 2;
        } else {
            *index += 1;
        }
    }
    if depth > 0 {
        return Err(format!("line {start_line}: unterminated EBNF comment"));
    }
    Ok(())
}

fn read_quoted(chars: &[char], index: &mut usize, line: usize) -> Result<Tok, String> {
    let quote = chars[*index];
    *index += 1;
    let mut value = String::new();
    while *index < chars.len() {
        let c = chars[*index];
        if c == '\n' {
            return Err(format!("line {line}: unterminated EBNF string literal"));
        }
        if c == quote {
            *index += 1;
            return Ok(Tok {
                kind: TokKind::Quoted(value),
                line,
            });
        }
        value.push(c);
        *index += 1;
    }
    Err(format!("line {line}: unterminated EBNF string literal"))
}

fn read_special(chars: &[char], index: &mut usize, line: &mut usize) -> Result<Tok, String> {
    let start_line = *line;
    *index += 1;
    let mut value = String::new();
    while *index < chars.len() {
        let c = chars[*index];
        if c == '\n' {
            *line += 1;
        }
        if c == '?' {
            *index += 1;
            return Ok(Tok {
                kind: TokKind::Special(value.trim().to_owned()),
                line: start_line,
            });
        }
        value.push(c);
        *index += 1;
    }
    Err(format!("line {start_line}: unterminated ?...? sequence"))
}

fn tokenize(source: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut line = 1;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\n' {
            line += 1;
            index += 1;
        } else if ch.is_whitespace() {
            index += 1;
        } else if ch == '(' && index + 1 < chars.len() && chars[index + 1] == '*' {
            skip_comment(&chars, &mut index, &mut line)?;
        } else if ch == '"' || ch == '\'' {
            tokens.push(read_quoted(&chars, &mut index, line)?);
        } else if ch == '?' {
            tokens.push(read_special(&chars, &mut index, &mut line)?);
        } else if ch == '\u{2026}' {
            tokens.push(Tok {
                kind: TokKind::Ellipsis,
                line,
            });
            index += 1;
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let start = index;
            index += 1;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || chars[index] == '_'
                    || chars[index] == '-')
            {
                index += 1;
            }
            tokens.push(Tok {
                kind: TokKind::Ident(chars[start..index].iter().collect()),
                line,
            });
        } else {
            let kind = match ch {
                '=' => TokKind::Equals,
                ';' => TokKind::Semicolon,
                '|' => TokKind::Pipe,
                '(' => TokKind::LParen,
                ')' => TokKind::RParen,
                '[' => TokKind::LBracket,
                ']' => TokKind::RBracket,
                '{' => TokKind::LBrace,
                '}' => TokKind::RBrace,
                other => {
                    return Err(format!(
                        "line {line}: unexpected character `{other}` in EBNF"
                    ));
                }
            };
            tokens.push(Tok { kind, line });
            index += 1;
        }
    }
    tokens.push(Tok {
        kind: TokKind::Eof,
        line,
    });
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Tok],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.tokens[self.pos]
    }

    fn at_eof(&self) -> bool {
        self.peek().kind == TokKind::Eof
    }

    fn next(&mut self) -> &Tok {
        let tok = &self.tokens[self.pos];
        if tok.kind != TokKind::Eof {
            self.pos += 1;
        }
        tok
    }

    fn expect(&mut self, expected: &TokKind, label: &str) -> Result<(), String> {
        let tok = self.peek().clone();
        if &tok.kind == expected {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!(
                "line {}: expected {label}, found {:?}",
                tok.line, tok.kind
            ))
        }
    }

    fn parse_rule(&mut self) -> Result<EbnfRule, String> {
        let tok = self.next().clone();
        let TokKind::Ident(name) = tok.kind else {
            return Err(format!(
                "line {}: expected rule name, found {:?}",
                tok.line, tok.kind
            ));
        };
        self.expect(&TokKind::Equals, "`=`")?;
        let expr = self.parse_alt()?;
        self.expect(&TokKind::Semicolon, "`;`")?;
        Ok(EbnfRule {
            name,
            expr,
            line: tok.line,
        })
    }

    fn parse_alt(&mut self) -> Result<EbnfExpr, String> {
        let mut branches = vec![self.parse_seq()?];
        while self.peek().kind == TokKind::Pipe {
            self.pos += 1;
            branches.push(self.parse_seq()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(EbnfExpr::Alt(branches))
        }
    }

    fn parse_seq(&mut self) -> Result<EbnfExpr, String> {
        let mut items = Vec::new();
        while !matches!(
            self.peek().kind,
            TokKind::Pipe
                | TokKind::Semicolon
                | TokKind::RParen
                | TokKind::RBracket
                | TokKind::RBrace
                | TokKind::Eof
        ) {
            items.push(self.parse_atom()?);
        }
        if items.is_empty() {
            return Err(format!(
                "line {}: empty alternative in EBNF rule",
                self.peek().line
            ));
        }
        if items.len() == 1 {
            Ok(items.remove(0))
        } else {
            Ok(EbnfExpr::Seq(items))
        }
    }

    fn parse_atom(&mut self) -> Result<EbnfExpr, String> {
        let tok = self.next().clone();
        match tok.kind {
            TokKind::Ident(name) => Ok(EbnfExpr::Nonterminal(name)),
            TokKind::Quoted(text) => {
                if self.peek().kind == TokKind::Ellipsis {
                    self.pos += 1;
                    let end = self.next().clone();
                    let TokKind::Quoted(end_text) = end.kind else {
                        return Err(format!(
                            "line {}: expected quoted range end after ellipsis",
                            end.line
                        ));
                    };
                    Ok(EbnfExpr::Range(text, end_text))
                } else {
                    Ok(EbnfExpr::Terminal(text))
                }
            }
            TokKind::Special(text) => Ok(EbnfExpr::Special(text)),
            TokKind::LParen => {
                let inner = self.parse_alt()?;
                self.expect(&TokKind::RParen, "`)`")?;
                Ok(inner)
            }
            TokKind::LBracket => {
                let inner = self.parse_alt()?;
                self.expect(&TokKind::RBracket, "`]`")?;
                Ok(EbnfExpr::Opt(Box::new(inner)))
            }
            TokKind::LBrace => {
                let inner = self.parse_alt()?;
                self.expect(&TokKind::RBrace, "`}`")?;
                Ok(EbnfExpr::Rep(Box::new(inner)))
            }
            other => Err(format!(
                "line {}: unexpected token {:?} in EBNF expression",
                tok.line, other
            )),
        }
    }
}
