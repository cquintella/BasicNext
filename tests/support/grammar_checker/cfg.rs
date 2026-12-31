// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Desugaring of ISO 14977 EBNF into a BNF context-free grammar plus
//! `nullable`, `FIRST`, `FOLLOW`, and shortest terminal derivations.

use std::collections::{BTreeMap, BTreeSet};

use super::ebnf::{EbnfExpr, EbnfGrammar};

/// Lexer-provided terminal classes referenced by the syntax grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LexTerm {
    Ident,
    IntegerLiteral,
    FloatingLiteral,
    StringLiteral,
    Newline,
    Eof,
}

/// Terminal symbol of the compiled CFG.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Terminal {
    /// Quoted keyword, operator, punctuation, or contextual identifier literal.
    Literal(String),
    /// Lexer token class (`identifier`, `integer-literal`, `NEWLINE`, `EOF`, ...).
    Lex(LexTerm),
    /// Synthetic end-of-input marker for augmented LR(1) analysis.
    AugEnd,
}

/// Grammar symbol: either a terminal ID or a nonterminal ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sym {
    Term(usize),
    Nt(usize),
}

/// One BNF production `lhs -> rhs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub lhs: usize,
    pub rhs: Vec<Sym>,
    /// Name of the original EBNF rule from which this BNF rule was desugared.
    pub origin: String,
}

/// Compiled BNF grammar with precomputed static sets.
#[derive(Clone, Debug)]
pub struct Cfg {
    pub terminals: Vec<Terminal>,
    pub term_ids: BTreeMap<Terminal, usize>,
    pub nonterminals: Vec<String>,
    pub nt_ids: BTreeMap<String, usize>,
    pub rules: Vec<Rule>,
    pub rules_by_lhs: Vec<Vec<usize>>,
    /// Quoted terminals in syntax rules that are valid non-reserved identifiers
    /// (e.g. `"Clock"`, `"Args"`), so `identifier` also derives them.
    pub contextual_identifiers: BTreeSet<String>,
    pub nullable: Vec<bool>,
    pub first: Vec<BTreeSet<usize>>,
    pub follow: Vec<BTreeSet<usize>>,
    /// Shortest terminal sequence derivable from each nonterminal (`None` if unproductive).
    pub min_string: Vec<Option<Vec<usize>>>,
    /// Helper `{ X }` repetitions whose body `X` is nullable (inherent ambiguity).
    pub nullable_repetitions: Vec<String>,
}

const LEX_BOUNDARY: &[(&str, LexTerm)] = &[
    ("NEWLINE", LexTerm::Newline),
    ("EOF", LexTerm::Eof),
    ("integer-literal", LexTerm::IntegerLiteral),
    ("floating-literal", LexTerm::FloatingLiteral),
    ("string-literal", LexTerm::StringLiteral),
];

fn lex_boundary(name: &str) -> Option<LexTerm> {
    LEX_BOUNDARY
        .iter()
        .find_map(|(n, term)| (*n == name).then_some(*term))
}

fn is_identifier_spelling(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

impl Cfg {
    /// Compiles the syntax portion of an `EbnfGrammar` starting from `start_rule`
    /// into BNF and computes `nullable`, `FIRST`, `FOLLOW`, and `min_string`.
    ///
    /// # Errors
    ///
    /// Returns an error if `start_rule` or any reachable syntax nonterminal is missing
    /// or contains lexical-only constructs (`Range`/`Special`).
    pub fn from_ebnf(
        ebnf: &EbnfGrammar,
        start_rule: &str,
        reserved_words: &[&str],
        special_floats: &[&str],
    ) -> Result<Self, String> {
        let mut reachable = Vec::new();
        let mut visited = BTreeSet::new();
        collect_reachable(ebnf, start_rule, &mut visited, &mut reachable)?;

        let mut builder = Builder::new();
        // Reserve core lexer terminals up front for deterministic IDs.
        for lex in [
            LexTerm::Ident,
            LexTerm::IntegerLiteral,
            LexTerm::FloatingLiteral,
            LexTerm::StringLiteral,
            LexTerm::Newline,
            LexTerm::Eof,
        ] {
            builder.intern_term(Terminal::Lex(lex));
        }
        builder.intern_term(Terminal::AugEnd);

        // Pre-declare all reachable syntax nonterminals.
        for name in &reachable {
            builder.intern_nt(name);
        }
        let ident_nt = builder.intern_nt("identifier");

        let mut rep_body_nts = Vec::new();
        for name in &reachable {
            let rule = &ebnf.rules[ebnf.by_name[name]];
            let lhs = builder.intern_nt(name);
            let branches = builder.lower_alt(&rule.expr, name, &mut rep_body_nts)?;
            for rhs in branches {
                builder.push_rule(lhs, rhs, name);
            }
        }

        // Discover quoted terminals that are ordinary identifiers (not reserved words
        // and not special float literals like NAN/INF) so `identifier` also derives them.
        let mut contextual_identifiers = BTreeSet::new();
        let ident_term = builder.intern_term(Terminal::Lex(LexTerm::Ident));
        builder.push_rule(ident_nt, vec![Sym::Term(ident_term)], "identifier");
        let existing_terms: Vec<Terminal> = builder.terminals.clone();
        for (tid, term) in existing_terms.iter().enumerate() {
            if let Terminal::Literal(text) = term
                && is_identifier_spelling(text)
                && !reserved_words.contains(&text.as_str())
                && !special_floats.contains(&text.as_str())
            {
                contextual_identifiers.insert(text.clone());
                builder.push_rule(ident_nt, vec![Sym::Term(tid)], "identifier");
            }
        }

        let start_nt = builder.nt_ids[start_rule];
        let mut cfg = builder.finish(contextual_identifiers);
        cfg.compute_static_sets(start_nt);
        for (origin, body_nt) in rep_body_nts {
            if cfg.nullable[body_nt] {
                cfg.nullable_repetitions.push(origin);
            }
        }
        Ok(cfg)
    }

    /// Formats a terminal for diagnostics.
    #[must_use]
    pub fn term_label(&self, tid: usize) -> String {
        match &self.terminals[tid] {
            Terminal::Literal(text) => format!("\"{text}\""),
            Terminal::Lex(LexTerm::Ident) => "IDENT".to_owned(),
            Terminal::Lex(LexTerm::IntegerLiteral) => "INT".to_owned(),
            Terminal::Lex(LexTerm::FloatingLiteral) => "FLOAT".to_owned(),
            Terminal::Lex(LexTerm::StringLiteral) => "STR".to_owned(),
            Terminal::Lex(LexTerm::Newline) => "NEWLINE".to_owned(),
            Terminal::Lex(LexTerm::Eof) => "EOF".to_owned(),
            Terminal::AugEnd => "$".to_owned(),
        }
    }

    /// Formats a symbol for diagnostics.
    #[must_use]
    pub fn sym_label(&self, sym: Sym) -> String {
        match sym {
            Sym::Term(tid) => self.term_label(tid),
            Sym::Nt(nt) => self.nonterminals[nt].clone(),
        }
    }

    /// Formats a production rule as `lhs -> rhs...`.
    #[must_use]
    pub fn format_rule(&self, rule_id: usize) -> String {
        let rule = &self.rules[rule_id];
        let lhs = &self.nonterminals[rule.lhs];
        if rule.rhs.is_empty() {
            format!("{lhs} -> ε")
        } else {
            let rhs: Vec<String> = rule.rhs.iter().map(|s| self.sym_label(*s)).collect();
            format!("{lhs} -> {}", rhs.join(" "))
        }
    }

    /// Computes `FIRST` of a symbol slice plus whether the whole slice is nullable.
    #[must_use]
    pub fn first_of_slice(&self, slice: &[Sym]) -> (BTreeSet<usize>, bool) {
        let mut out = BTreeSet::new();
        for &sym in slice {
            match sym {
                Sym::Term(tid) => {
                    out.insert(tid);
                    return (out, false);
                }
                Sym::Nt(nt) => {
                    out.extend(&self.first[nt]);
                    if !self.nullable[nt] {
                        return (out, false);
                    }
                }
            }
        }
        (out, true)
    }

    /// The shortest terminal sequence of `slice`; none if a symbol has none.
    #[must_use]
    pub fn shortest(&self, slice: &[Sym]) -> Option<Vec<usize>> {
        let mut tokens = Vec::new();
        for &sym in slice {
            match sym {
                Sym::Term(tid) => tokens.push(tid),
                Sym::Nt(nt) => tokens.extend(self.min_string[nt].as_ref()?),
            }
        }
        Some(tokens)
    }

    fn compute_static_sets(&mut self, start_nt: usize) {
        self.compute_nullable();
        self.compute_first();
        self.compute_follow(start_nt);
        self.compute_min_strings();
    }

    fn compute_nullable(&mut self) {
        self.nullable = vec![false; self.nonterminals.len()];
        let mut changed = true;
        while changed {
            changed = false;
            for rule in &self.rules {
                if !self.nullable[rule.lhs]
                    && rule.rhs.iter().all(|sym| match sym {
                        Sym::Term(_) => false,
                        Sym::Nt(nt) => self.nullable[*nt],
                    })
                {
                    self.nullable[rule.lhs] = true;
                    changed = true;
                }
            }
        }
    }

    fn compute_first(&mut self) {
        self.first = vec![BTreeSet::new(); self.nonterminals.len()];
        let mut changed = true;
        while changed {
            changed = false;
            for rule in &self.rules {
                for &sym in &rule.rhs {
                    match sym {
                        Sym::Term(tid) => {
                            if self.first[rule.lhs].insert(tid) {
                                changed = true;
                            }
                            break;
                        }
                        Sym::Nt(nt) => {
                            let additions: Vec<usize> = self.first[nt].iter().copied().collect();
                            for tid in additions {
                                if self.first[rule.lhs].insert(tid) {
                                    changed = true;
                                }
                            }
                            if !self.nullable[nt] {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    fn compute_follow(&mut self, start_nt: usize) {
        self.follow = vec![BTreeSet::new(); self.nonterminals.len()];
        let aug_end = self.term_ids[&Terminal::AugEnd];
        self.follow[start_nt].insert(aug_end);
        let mut changed = true;
        while changed {
            changed = false;
            for rule_idx in 0..self.rules.len() {
                let lhs = self.rules[rule_idx].lhs;
                let rhs = self.rules[rule_idx].rhs.clone();
                for (pos, &sym) in rhs.iter().enumerate() {
                    let Sym::Nt(nt) = sym else { continue };
                    let (mut trailer_first, trailer_nullable) =
                        self.first_of_slice(&rhs[pos + 1..]);
                    if trailer_nullable {
                        trailer_first.extend(&self.follow[lhs]);
                    }
                    for tid in trailer_first {
                        if self.follow[nt].insert(tid) {
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    fn compute_min_strings(&mut self) {
        self.min_string = vec![None; self.nonterminals.len()];
        let mut changed = true;
        while changed {
            changed = false;
            for rule in &self.rules {
                let mut candidate = Vec::new();
                let mut complete = true;
                for &sym in &rule.rhs {
                    match sym {
                        Sym::Term(tid) => candidate.push(tid),
                        Sym::Nt(nt) => {
                            if let Some(sub) = &self.min_string[nt] {
                                candidate.extend(sub);
                            } else {
                                complete = false;
                                break;
                            }
                        }
                    }
                }
                if complete
                    && self.min_string[rule.lhs]
                        .as_ref()
                        .is_none_or(|prev| candidate.len() < prev.len())
                {
                    self.min_string[rule.lhs] = Some(candidate);
                    changed = true;
                }
            }
        }
    }
}

fn collect_reachable(
    ebnf: &EbnfGrammar,
    name: &str,
    visited: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) -> Result<(), String> {
    if lex_boundary(name).is_some() || name == "identifier" {
        return Ok(());
    }
    if !visited.insert(name.to_owned()) {
        return Ok(());
    }
    let Some(&idx) = ebnf.by_name.get(name) else {
        return Err(format!("undefined EBNF nonterminal `{name}`"));
    };
    order.push(name.to_owned());
    let expr = &ebnf.rules[idx].expr;
    collect_expr_refs(ebnf, expr, visited, order)
}

fn collect_expr_refs(
    ebnf: &EbnfGrammar,
    expr: &EbnfExpr,
    visited: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) -> Result<(), String> {
    match expr {
        EbnfExpr::Alt(items) | EbnfExpr::Seq(items) => {
            for item in items {
                collect_expr_refs(ebnf, item, visited, order)?;
            }
            Ok(())
        }
        EbnfExpr::Opt(inner) | EbnfExpr::Rep(inner) => {
            collect_expr_refs(ebnf, inner, visited, order)
        }
        EbnfExpr::Nonterminal(name) => collect_reachable(ebnf, name, visited, order),
        EbnfExpr::Terminal(_) => Ok(()),
        EbnfExpr::Range(a, b) => Err(format!("lexical range `{a}…{b}` reached from syntax")),
        EbnfExpr::Special(s) => Err(format!("lexical predicate `?{s}?` reached from syntax")),
    }
}

struct Builder {
    terminals: Vec<Terminal>,
    term_ids: BTreeMap<Terminal, usize>,
    nonterminals: Vec<String>,
    nt_ids: BTreeMap<String, usize>,
    rules: Vec<Rule>,
    helper_counter: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            terminals: Vec::new(),
            term_ids: BTreeMap::new(),
            nonterminals: Vec::new(),
            nt_ids: BTreeMap::new(),
            rules: Vec::new(),
            helper_counter: 0,
        }
    }

    fn intern_term(&mut self, term: Terminal) -> usize {
        if let Some(&id) = self.term_ids.get(&term) {
            return id;
        }
        let id = self.terminals.len();
        self.terminals.push(term.clone());
        self.term_ids.insert(term, id);
        id
    }

    fn intern_nt(&mut self, name: &str) -> usize {
        if let Some(&id) = self.nt_ids.get(name) {
            return id;
        }
        let id = self.nonterminals.len();
        self.nonterminals.push(name.to_owned());
        self.nt_ids.insert(name.to_owned(), id);
        id
    }

    fn fresh_nt(&mut self, origin: &str, kind: &str) -> usize {
        self.helper_counter += 1;
        let name = format!("{origin}${kind}{}", self.helper_counter);
        self.intern_nt(&name)
    }

    fn push_rule(&mut self, lhs: usize, rhs: Vec<Sym>, origin: &str) {
        self.rules.push(Rule {
            lhs,
            rhs,
            origin: origin.to_owned(),
        });
    }

    fn lower_alt(
        &mut self,
        expr: &EbnfExpr,
        origin: &str,
        rep_bodies: &mut Vec<(String, usize)>,
    ) -> Result<Vec<Vec<Sym>>, String> {
        match expr {
            EbnfExpr::Alt(branches) => {
                let mut out = Vec::new();
                for branch in branches {
                    out.extend(self.lower_alt(branch, origin, rep_bodies)?);
                }
                Ok(out)
            }
            other => Ok(vec![self.lower_seq(other, origin, rep_bodies)?]),
        }
    }

    fn lower_seq(
        &mut self,
        expr: &EbnfExpr,
        origin: &str,
        rep_bodies: &mut Vec<(String, usize)>,
    ) -> Result<Vec<Sym>, String> {
        match expr {
            EbnfExpr::Seq(items) => {
                let mut syms = Vec::new();
                for item in items {
                    syms.extend(self.lower_seq(item, origin, rep_bodies)?);
                }
                Ok(syms)
            }
            EbnfExpr::Alt(_) => {
                let helper = self.fresh_nt(origin, "grp");
                let branches = self.lower_alt(expr, origin, rep_bodies)?;
                for rhs in branches {
                    self.push_rule(helper, rhs, origin);
                }
                Ok(vec![Sym::Nt(helper)])
            }
            EbnfExpr::Opt(inner) => {
                let helper = self.fresh_nt(origin, "opt");
                self.push_rule(helper, Vec::new(), origin);
                let branches = self.lower_alt(inner, origin, rep_bodies)?;
                for rhs in branches {
                    self.push_rule(helper, rhs, origin);
                }
                Ok(vec![Sym::Nt(helper)])
            }
            EbnfExpr::Rep(inner) => {
                let body = self.fresh_nt(origin, "item");
                let branches = self.lower_alt(inner, origin, rep_bodies)?;
                for rhs in branches {
                    self.push_rule(body, rhs, origin);
                }
                rep_bodies.push((origin.to_owned(), body));
                let rep = self.fresh_nt(origin, "rep");
                self.push_rule(rep, Vec::new(), origin);
                self.push_rule(rep, vec![Sym::Nt(rep), Sym::Nt(body)], origin);
                Ok(vec![Sym::Nt(rep)])
            }
            EbnfExpr::Terminal(text) => {
                let tid = self.intern_term(Terminal::Literal(text.clone()));
                Ok(vec![Sym::Term(tid)])
            }
            EbnfExpr::Nonterminal(name) => {
                if let Some(lex) = lex_boundary(name) {
                    let tid = self.intern_term(Terminal::Lex(lex));
                    Ok(vec![Sym::Term(tid)])
                } else {
                    let nt = self.intern_nt(name);
                    Ok(vec![Sym::Nt(nt)])
                }
            }
            EbnfExpr::Range(a, b) => Err(format!("range `{a}…{b}` in `{origin}`")),
            EbnfExpr::Special(s) => Err(format!("special `?{s}?` in `{origin}`")),
        }
    }

    fn finish(self, contextual_identifiers: BTreeSet<String>) -> Cfg {
        let mut rules_by_lhs = vec![Vec::new(); self.nonterminals.len()];
        for (idx, rule) in self.rules.iter().enumerate() {
            rules_by_lhs[rule.lhs].push(idx);
        }
        Cfg {
            terminals: self.terminals,
            term_ids: self.term_ids,
            nonterminals: self.nonterminals,
            nt_ids: self.nt_ids,
            rules: self.rules,
            rules_by_lhs,
            contextual_identifiers,
            nullable: Vec::new(),
            first: Vec::new(),
            follow: Vec::new(),
            min_string: Vec::new(),
            nullable_repetitions: Vec::new(),
        }
    }
}
