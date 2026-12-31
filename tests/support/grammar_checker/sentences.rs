// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The shortest sentence of the grammar that uses each production, the source
//! text of a sentence, and the source files of a corpus.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use super::cfg::{Cfg, LexTerm, Sym, Terminal};

/// The shortest sentence of `start_nt` that uses each production, by its index.
/// None for a production that no sentence uses.
#[must_use]
pub fn sentence_of_each_production(cfg: &Cfg, start_nt: usize) -> Vec<Option<Vec<usize>>> {
    // The shortest text before and after each nonterminal in a sentence.
    let mut around: BTreeMap<usize, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    let mut queue = BTreeSet::from([(0usize, start_nt, Vec::new(), Vec::new())]);
    while let Some((length, nt, before, after)) = queue.pop_first() {
        if around.contains_key(&nt) {
            continue;
        }
        for &rule in &cfg.rules_by_lhs[nt] {
            let rhs = &cfg.rules[rule].rhs;
            for (at, &sym) in rhs.iter().enumerate() {
                let Sym::Nt(inner) = sym else { continue };
                let (Some(left), Some(right)) =
                    (cfg.shortest(&rhs[..at]), cfg.shortest(&rhs[at + 1..]))
                else {
                    continue;
                };
                let longer = length + left.len() + right.len();
                let left = [before.clone(), left].concat();
                let right = [right, after.clone()].concat();
                queue.insert((longer, inner, left, right));
            }
        }
        around.insert(nt, (before, after));
    }
    cfg.rules
        .iter()
        .map(|rule| {
            let (before, after) = around.get(&rule.lhs)?;
            Some([before.clone(), cfg.shortest(&rule.rhs)?, after.clone()].concat())
        })
        .collect()
}

/// Source text that the lexer reads as `sentence`.
#[must_use]
pub fn source_of(cfg: &Cfg, sentence: &[usize]) -> String {
    sentence
        .iter()
        .map(|&term| match &cfg.terminals[term] {
            Terminal::Literal(text) => format!("{text} "),
            // A HOST capability name starts with a capital letter (host.md).
            Terminal::Lex(LexTerm::Ident) => "X ".to_owned(),
            Terminal::Lex(LexTerm::IntegerLiteral) => "1 ".to_owned(),
            Terminal::Lex(LexTerm::FloatingLiteral) => "1.5 ".to_owned(),
            Terminal::Lex(LexTerm::StringLiteral) => "\"s\" ".to_owned(),
            Terminal::Lex(LexTerm::Newline) => "\n".to_owned(),
            Terminal::Lex(LexTerm::Eof) | Terminal::AugEnd => String::new(),
        })
        .collect()
}

/// The `.bn` files below `directory`, in order. A missing directory fails.
#[must_use]
pub fn bn_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).expect("read a fixture directory") {
        let path = entry.expect("fixture entry").path();
        if path.is_dir() {
            files.extend(bn_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "bn") {
            files.push(path);
        }
    }
    files.sort();
    files
}
