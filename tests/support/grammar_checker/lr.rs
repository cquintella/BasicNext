// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Static LR(0) automaton construction, LALR(1) lookahead propagation,
//! conflict extraction, and conflict-guided Earley witness search.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    cfg::{Cfg, Sym, Terminal},
    earley::{ParseCount, parse_count, shortest_sentences},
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
    state: usize,
}

/// Summary of static LALR(1) analysis for a CFG.
#[derive(Clone, Debug)]
pub struct LrAnalysis {
    pub state_count: usize,
    pub conflicts: Vec<LrConflict>,
    transitions: Vec<BTreeMap<Sym, usize>>,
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
    let mut queue = VecDeque::new();

    let init_kernel = vec![Lr0Item {
        rule: aug_rule,
        dot: 0,
    }];
    kernel_ids.insert(init_kernel.clone(), 0);
    kernels.push(init_kernel);
    transitions.push(BTreeMap::new());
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
                queue.push_back(id);
                id
            };
            transitions[state].insert(sym, target);
        }
    }

    Lr0Automaton {
        kernels,
        transitions,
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
                    state,
                });
            }
        }
    }

    LrAnalysis {
        state_count: auto.kernels.len(),
        conflicts,
        transitions: auto.transitions,
    }
}

/// The shortest sentences that reach `conflict` with a reading that ends one of
/// its rules before its lookahead, and go on with that lookahead.
fn conflict_sentences(
    cfg: &Cfg,
    start_nt: usize,
    analysis: &LrAnalysis,
    conflict: &LrConflict,
) -> BTreeSet<Vec<usize>> {
    let (ConflictKind::ShiftReduce { reduce_rules, .. }
    | ConflictKind::ReduceReduce { reduce_rules }) = &conflict.kind;
    let mut sentences = BTreeSet::new();
    for &rule in reduce_rules {
        let Some(mut prefix) = prefix_before(cfg, start_nt, analysis, conflict, rule) else {
            continue;
        };
        if conflict.lookahead == cfg.term_ids[&Terminal::AugEnd] {
            sentences.insert(prefix);
        } else {
            prefix.push(conflict.lookahead);
            sentences.extend(shortest_sentences(cfg, start_nt, &prefix));
        }
    }
    sentences
}

/// The shortest prefix after which `rule` ends in the state of `conflict` and
/// its lookahead may follow. The path carries whether the lookahead may follow
/// the item it is in: a path chosen by its length alone may reach the state
/// where the lookahead cannot come.
fn prefix_before(
    cfg: &Cfg,
    start_nt: usize,
    analysis: &LrAnalysis,
    conflict: &LrConflict,
    rule: usize,
) -> Option<Vec<usize>> {
    let aug_rule = cfg.rules.len();
    let start_sym = Sym::Nt(start_nt);
    let first = Lr0Item {
        rule: aug_rule,
        dot: 0,
    };
    let may_end = conflict.lookahead == cfg.term_ids[&Terminal::AugEnd];
    let goal = Lr0Item {
        rule,
        dot: cfg.rules[rule].rhs.len(),
    };
    let mut queue = BTreeSet::from([(0usize, Vec::new(), 0usize, first, may_end)]);
    let mut seen = BTreeSet::new();
    while let Some((length, prefix, state, item, follows)) = queue.pop_first() {
        if !seen.insert((state, item, follows)) {
            continue;
        }
        if follows && state == conflict.state && item == goal {
            return Some(prefix);
        }
        let Some(sym) = next_item_sym(cfg, item, aug_rule, start_sym) else {
            continue;
        };
        if let Some(read) = cfg.shortest(&[sym]) {
            let mut longer = prefix.clone();
            longer.extend(&read);
            let next = Lr0Item {
                rule: item.rule,
                dot: item.dot + 1,
            };
            let target = analysis.transitions[state][&sym];
            queue.insert((length + read.len(), longer, target, next, follows));
        }
        if let Sym::Nt(nt) = sym {
            let rest = cfg
                .rules
                .get(item.rule)
                .map_or(&[][..], |rule| &rule.rhs[item.dot + 1..]);
            let (starts, nullable) = cfg.first_of_slice(rest);
            let follows = starts.contains(&conflict.lookahead) || (nullable && follows);
            for &rule in &cfg.rules_by_lhs[nt] {
                let begun = Lr0Item { rule, dot: 0 };
                queue.insert((length, prefix.clone(), state, begun, follows));
            }
        }
    }
    None
}

/// What the search of [`search_conflict_witnesses`] tried and found.
#[derive(Clone, Debug)]
pub struct WitnessSearch {
    /// Sentences tried for each conflict, in the order of the analysis.
    pub tried: Vec<usize>,
    pub witnesses: Vec<AmbiguityWitness>,
}

/// Tests each LALR(1) conflict with the exact Earley checker: the shortest
/// sentences that reach the conflict and go on with its lookahead, one for each
/// way of reading it. A conflict that is an ambiguity has two derivations of
/// one of them; the search is a test of short sentences, not a proof.
#[must_use]
pub fn search_conflict_witnesses(
    cfg: &Cfg,
    start_nt: usize,
    analysis: &LrAnalysis,
) -> WitnessSearch {
    let mut search = WitnessSearch {
        tried: Vec::new(),
        witnesses: Vec::new(),
    };
    for conflict in &analysis.conflicts {
        let sentences = conflict_sentences(cfg, start_nt, analysis, conflict);
        search.tried.push(sentences.len());
        let witness =
            sentences
                .iter()
                .find_map(|sentence| match parse_count(cfg, start_nt, sentence) {
                    ParseCount::Ambiguous { witness } => Some(witness),
                    ParseCount::Unique | ParseCount::Rejected { .. } => None,
                });
        if let Some(detail) = witness {
            search.witnesses.push(AmbiguityWitness {
                origin_rules: conflict.origin_rules.clone(),
                detail,
            });
        }
    }
    search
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
