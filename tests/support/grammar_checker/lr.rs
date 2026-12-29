// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static LR(0) automaton construction, LALR(1) lookahead propagation,
//! conflict extraction, and conflict-guided Earley witness search.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    cfg::{Cfg, Sym, Terminal},
    earley::{ParseCount, parse_count},
};

/// Kind of LALR(1) conflict on a single `(state, lookahead)` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    ShiftReduce {
        shift_target: usize,
        reduce_rules: Vec<usize>,
    },
    ReduceReduce {
        reduce_rules: Vec<usize>,
    },
}

/// One LALR(1) conflict discovered in the automaton.
#[derive(Clone, Debug)]
pub struct LrConflict {
    pub lookahead: usize,
    pub kind: ConflictKind,
    /// Origin EBNF rule names participating in the conflict.
    pub origin_rules: BTreeSet<String>,
    /// Shortest symbol sequence from state 0 to the conflict state.
    pub access_symbols: Vec<Sym>,
}

/// Summary of static LALR(1) analysis for a CFG.
#[derive(Clone, Debug)]
pub struct LrAnalysis {
    pub state_count: usize,
    pub conflicts: Vec<LrConflict>,
    pub shifts_by_state: Vec<BTreeMap<Sym, usize>>,
}

/// A concrete token sequence verified by Earley to have `>= 2` derivations.
#[derive(Clone, Debug)]
pub struct AmbiguityWitness {
    pub origin_rules: BTreeSet<String>,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Lr0Item {
    rule: usize,
    dot: usize,
}

/// Compact terminal bitset for fast LALR(1) lookahead propagation.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TermBits {
    words: Vec<u64>,
}

impl TermBits {
    fn new(term_count: usize) -> Self {
        Self {
            words: vec![0; term_count.div_ceil(64)],
        }
    }

    fn insert(&mut self, tid: usize) -> bool {
        let word = tid / 64;
        let mask = 1u64 << (tid % 64);
        let before = self.words[word];
        self.words[word] = before | mask;
        (before & mask) == 0
    }

    fn union_with(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (dst, &src) in self.words.iter_mut().zip(&other.words) {
            let before = *dst;
            *dst = before | src;
            if *dst != before {
                changed = true;
            }
        }
        changed
    }

    fn to_vec(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for (word_idx, &word) in self.words.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let tz = bits.trailing_zeros() as usize;
                out.push(word_idx * 64 + tz);
                bits &= bits - 1;
            }
        }
        out
    }
}

struct Lr0Automaton {
    kernels: Vec<Vec<Lr0Item>>,
    transitions: Vec<BTreeMap<Sym, usize>>,
    parent: Vec<Option<(usize, Sym)>>,
}

fn next_item_sym(cfg: &Cfg, item: Lr0Item, aug_rule: usize, start_sym: Sym) -> Option<Sym> {
    if item.rule == aug_rule {
        (item.dot == 0).then_some(start_sym)
    } else {
        cfg.rules[item.rule].rhs.get(item.dot).copied()
    }
}

fn build_lr0(cfg: &Cfg, aug_rule: usize, start_sym: Sym) -> Lr0Automaton {
    let mut kernels: Vec<Vec<Lr0Item>> = Vec::new();
    let mut kernel_ids: BTreeMap<Vec<Lr0Item>, usize> = BTreeMap::new();
    let mut transitions: Vec<BTreeMap<Sym, usize>> = Vec::new();
    let mut parent: Vec<Option<(usize, Sym)>> = Vec::new();
    let mut queue = VecDeque::new();

    let init_kernel = vec![Lr0Item {
        rule: aug_rule,
        dot: 0,
    }];
    kernel_ids.insert(init_kernel.clone(), 0);
    kernels.push(init_kernel);
    transitions.push(BTreeMap::new());
    parent.push(None);
    queue.push_back(0usize);

    while let Some(state) = queue.pop_front() {
        let closed = lr0_closure(cfg, &kernels[state], aug_rule, start_sym);
        let mut grouped: BTreeMap<Sym, BTreeSet<Lr0Item>> = BTreeMap::new();
        for item in closed {
            if let Some(sym) = next_item_sym(cfg, item, aug_rule, start_sym) {
                grouped.entry(sym).or_default().insert(Lr0Item {
                    rule: item.rule,
                    dot: item.dot + 1,
                });
            }
        }
        for (sym, next_set) in grouped {
            let next_kernel: Vec<Lr0Item> = next_set.into_iter().collect();
            let target = if let Some(&existing) = kernel_ids.get(&next_kernel) {
                existing
            } else {
                let id = kernels.len();
                kernel_ids.insert(next_kernel.clone(), id);
                kernels.push(next_kernel);
                transitions.push(BTreeMap::new());
                parent.push(Some((state, sym)));
                queue.push_back(id);
                id
            };
            transitions[state].insert(sym, target);
        }
    }

    Lr0Automaton {
        kernels,
        transitions,
        parent,
    }
}

fn propagate_lookaheads(
    cfg: &Cfg,
    auto: &Lr0Automaton,
    aug_rule: usize,
    start_sym: Sym,
    aug_end: usize,
) -> Vec<BTreeMap<Lr0Item, TermBits>> {
    let term_count = cfg.terminals.len();
    let mut kernel_la: Vec<BTreeMap<Lr0Item, TermBits>> = auto
        .kernels
        .iter()
        .map(|k| {
            k.iter()
                .map(|&item| (item, TermBits::new(term_count)))
                .collect()
        })
        .collect();
    kernel_la[0]
        .entry(Lr0Item {
            rule: aug_rule,
            dot: 0,
        })
        .or_insert_with(|| TermBits::new(term_count))
        .insert(aug_end);

    let mut changed = true;
    while changed {
        changed = false;
        for state in 0..auto.kernels.len() {
            let closed = lr1_closure(cfg, &kernel_la[state], aug_rule, start_sym, term_count);
            for (item, la) in closed {
                if let Some(sym) = next_item_sym(cfg, item, aug_rule, start_sym) {
                    let target = auto.transitions[state][&sym];
                    let advanced = Lr0Item {
                        rule: item.rule,
                        dot: item.dot + 1,
                    };
                    if let Some(dst) = kernel_la[target].get_mut(&advanced)
                        && dst.union_with(&la)
                    {
                        changed = true;
                    }
                }
            }
        }
    }
    kernel_la
}

/// Builds the LR(0) automaton, propagates LALR(1) lookaheads to a fixed point,
/// and returns all shift/reduce and reduce/reduce conflicts.
#[must_use]
pub fn analyze_lalr1(cfg: &Cfg, start_nt: usize) -> LrAnalysis {
    let term_count = cfg.terminals.len();
    let aug_end = cfg.term_ids[&Terminal::AugEnd];
    let aug_rule = cfg.rules.len();
    let start_sym = Sym::Nt(start_nt);

    let auto = build_lr0(cfg, aug_rule, start_sym);
    let kernel_la = propagate_lookaheads(cfg, &auto, aug_rule, start_sym, aug_end);

    let mut conflicts = Vec::new();
    for (state, state_la) in kernel_la.iter().enumerate() {
        let closed = lr1_closure(cfg, state_la, aug_rule, start_sym, term_count);
        let mut reductions: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (item, la) in &closed {
            if item.rule != aug_rule && item.dot == cfg.rules[item.rule].rhs.len() {
                for tid in la.to_vec() {
                    reductions.entry(tid).or_default().push(item.rule);
                }
            }
        }
        for (tid, mut reduce_rules) in reductions {
            reduce_rules.sort_unstable();
            reduce_rules.dedup();
            let shift_target = auto.transitions[state].get(&Sym::Term(tid)).copied();
            let conflict_kind = if let Some(target) = shift_target {
                Some(ConflictKind::ShiftReduce {
                    shift_target: target,
                    reduce_rules: reduce_rules.clone(),
                })
            } else if reduce_rules.len() >= 2 {
                Some(ConflictKind::ReduceReduce {
                    reduce_rules: reduce_rules.clone(),
                })
            } else {
                None
            };
            if let Some(kind) = conflict_kind {
                let mut origin_rules = BTreeSet::new();
                for &r in &reduce_rules {
                    origin_rules.insert(cfg.rules[r].origin.clone());
                }
                if shift_target.is_some() {
                    for item in closed.keys() {
                        if item.rule != aug_rule
                            && cfg.rules[item.rule].rhs.get(item.dot) == Some(&Sym::Term(tid))
                        {
                            origin_rules.insert(cfg.rules[item.rule].origin.clone());
                        }
                    }
                }
                conflicts.push(LrConflict {
                    lookahead: tid,
                    kind,
                    origin_rules,
                    access_symbols: access_path(&auto.parent, state),
                });
            }
        }
    }

    LrAnalysis {
        state_count: auto.kernels.len(),
        conflicts,
        shifts_by_state: auto.transitions,
    }
}

/// Synthesizes candidate token sequences from LALR(1) conflicts and tests each
/// with the exact Earley SPPF checker, returning confirmed `>= 2` derivation witnesses.
#[must_use]
pub fn search_conflict_witnesses(
    cfg: &Cfg,
    start_nt: usize,
    analysis: &LrAnalysis,
) -> Vec<AmbiguityWitness> {
    let mut witnesses = Vec::new();
    let mut seen_families: BTreeSet<BTreeSet<String>> = BTreeSet::new();

    // Group conflicts by origin-rule family to search diverse candidates fast.
    for conflict in &analysis.conflicts {
        if seen_families.contains(&conflict.origin_rules) {
            continue;
        }
        let Some(prefix) = expand_symbols(cfg, &conflict.access_symbols) else {
            continue;
        };
        // Candidate completions: try continuing from conflict lookahead through
        // shortest derivations of symbols reachable from the target state, plus
        // common closing tokens (`)`, `]`, NEWLINE, EOF).
        let mut candidates = Vec::new();
        if let ConflictKind::ShiftReduce { shift_target, .. } = &conflict.kind {
            let mut base = prefix.clone();
            base.push(conflict.lookahead);
            for tail in shortest_accept_tails(cfg, &analysis.shifts_by_state, *shift_target, 8) {
                let mut seq = base.clone();
                seq.extend(tail);
                candidates.push(seq);
            }
        }
        for seq in candidates {
            if let ParseCount::Ambiguous { witness } = parse_count(cfg, start_nt, &seq) {
                seen_families.insert(conflict.origin_rules.clone());
                witnesses.push(AmbiguityWitness {
                    origin_rules: conflict.origin_rules.clone(),
                    detail: witness,
                });
                break;
            }
        }
    }
    witnesses
}

fn expand_symbols(cfg: &Cfg, syms: &[Sym]) -> Option<Vec<usize>> {
    let mut tokens = Vec::new();
    for &sym in syms {
        match sym {
            Sym::Term(tid) => tokens.push(tid),
            Sym::Nt(nt) => tokens.extend(cfg.min_string[nt].as_ref()?),
        }
    }
    Some(tokens)
}

/// BFS from `state` collecting short terminal paths that reach `EOF` (or terminate).
fn shortest_accept_tails(
    cfg: &Cfg,
    transitions: &[BTreeMap<Sym, usize>],
    start_state: usize,
    max_depth: usize,
) -> Vec<Vec<usize>> {
    let eof_tid = cfg.term_ids[&Terminal::Lex(super::cfg::LexTerm::Eof)];
    let mut results = Vec::new();
    let mut visited = BTreeSet::new();
    let mut queue: VecDeque<(usize, Vec<usize>, usize)> = VecDeque::new();
    queue.push_back((start_state, Vec::new(), 0));
    visited.insert(start_state);

    while let Some((state, path, depth)) = queue.pop_front() {
        if let Some(&next) = transitions[state].get(&Sym::Term(eof_tid)) {
            let mut full = path.clone();
            full.push(eof_tid);
            results.push(full);
            let _ = next;
            if results.len() >= 4 {
                break;
            }
        }
        if depth >= max_depth {
            continue;
        }
        for (&sym, &next) in &transitions[state] {
            if !visited.insert(next) {
                continue;
            }
            let Some(mut step_tokens) = expand_symbols(cfg, &[sym]) else {
                continue;
            };
            if step_tokens.len() > 6 {
                continue;
            }
            let mut next_path = path.clone();
            next_path.append(&mut step_tokens);
            queue.push_back((next, next_path, depth + 1));
        }
    }
    results
}

fn lr0_closure(cfg: &Cfg, kernel: &[Lr0Item], aug_rule: usize, start_sym: Sym) -> Vec<Lr0Item> {
    let mut items: Vec<Lr0Item> = kernel.to_vec();
    let mut seen: BTreeSet<Lr0Item> = kernel.iter().copied().collect();
    let mut idx = 0;
    while idx < items.len() {
        let item = items[idx];
        idx += 1;
        let next = if item.rule == aug_rule {
            (item.dot == 0).then_some(start_sym)
        } else {
            cfg.rules[item.rule].rhs.get(item.dot).copied()
        };
        if let Some(Sym::Nt(nt)) = next {
            for &rule_id in &cfg.rules_by_lhs[nt] {
                let added = Lr0Item {
                    rule: rule_id,
                    dot: 0,
                };
                if seen.insert(added) {
                    items.push(added);
                }
            }
        }
    }
    items
}

fn lr1_closure(
    cfg: &Cfg,
    kernel: &BTreeMap<Lr0Item, TermBits>,
    aug_rule: usize,
    start_sym: Sym,
    term_count: usize,
) -> BTreeMap<Lr0Item, TermBits> {
    let mut closed = kernel.clone();
    let mut queue: VecDeque<Lr0Item> = kernel.keys().copied().collect();
    let mut in_queue: BTreeSet<Lr0Item> = kernel.keys().copied().collect();

    while let Some(item) = queue.pop_front() {
        in_queue.remove(&item);
        let (next, trailer) = if item.rule == aug_rule {
            if item.dot == 0 {
                (Some(start_sym), &[][..])
            } else {
                (None, &[][..])
            }
        } else {
            let rhs = &cfg.rules[item.rule].rhs;
            if item.dot < rhs.len() {
                (Some(rhs[item.dot]), &rhs[item.dot + 1..])
            } else {
                (None, &[][..])
            }
        };
        let Some(Sym::Nt(nt)) = next else { continue };
        let (first_trailer, trailer_nullable) = cfg.first_of_slice(trailer);
        let mut propagated = TermBits::new(term_count);
        for tid in first_trailer {
            propagated.insert(tid);
        }
        if trailer_nullable && let Some(parent_la) = closed.get(&item) {
            propagated.union_with(parent_la);
        }
        for &rule_id in &cfg.rules_by_lhs[nt] {
            let target = Lr0Item {
                rule: rule_id,
                dot: 0,
            };
            let entry = closed
                .entry(target)
                .or_insert_with(|| TermBits::new(term_count));
            if entry.union_with(&propagated) && in_queue.insert(target) {
                queue.push_back(target);
            }
        }
    }
    closed
}

fn access_path(parent: &[Option<(usize, Sym)>], mut state: usize) -> Vec<Sym> {
    let mut rev = Vec::new();
    while let Some((prev, sym)) = parent[state] {
        rev.push(sym);
        state = prev;
    }
    rev.reverse();
    rev
}
