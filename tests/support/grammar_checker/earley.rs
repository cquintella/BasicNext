// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Indexed Earley parser with Scott SPPF for exact derivation counting (0, 1, or >=2)
//! and concrete ambiguity witness reporting.

use std::collections::{BTreeMap, BTreeSet};

use super::cfg::{Cfg, Sym};

/// Verdict of parsing a token sequence under a CFG start nonterminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseCount {
    /// No derivation exists.
    Rejected { furthest_token: usize },
    /// Exactly one derivation exists.
    Unique,
    /// Two or more distinct derivations exist, with a witness description.
    Ambiguous { witness: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Item {
    rule: usize,
    dot: usize,
    origin: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SppfKey {
    Symbol(Sym, usize, usize),
    Intermediate(usize, usize, usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Packed {
    rule: usize,
    dot: usize,
    split: usize,
    left: Option<usize>,
    right: Option<usize>,
}

struct SppfNode {
    key: SppfKey,
    packed: BTreeSet<Packed>,
}

struct Sppf {
    nodes: Vec<SppfNode>,
    index: BTreeMap<SppfKey, usize>,
}

impl Sppf {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    fn intern(&mut self, key: SppfKey) -> usize {
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = self.nodes.len();
        self.nodes.push(SppfNode {
            key,
            packed: BTreeSet::new(),
        });
        self.index.insert(key, id);
        id
    }

    fn add_packed(&mut self, key: SppfKey, packed: Packed) -> usize {
        let id = self.intern(key);
        self.nodes[id].packed.insert(packed);
        id
    }
}

struct EarleyState<'a> {
    cfg: &'a Cfg,
    tokens: &'a [usize],
    chart: Vec<Vec<Item>>,
    seen: Vec<BTreeSet<Item>>,
    waiting: Vec<BTreeMap<usize, Vec<Item>>>,
    predicted: Vec<BTreeSet<usize>>,
    completed_empty: Vec<BTreeSet<usize>>,
    sppf: Sppf,
}

impl<'a> EarleyState<'a> {
    fn new(cfg: &'a Cfg, tokens: &'a [usize]) -> Self {
        let cols = tokens.len() + 1;
        Self {
            cfg,
            tokens,
            chart: vec![Vec::new(); cols],
            seen: vec![BTreeSet::new(); cols],
            waiting: vec![BTreeMap::new(); cols],
            predicted: vec![BTreeSet::new(); cols],
            completed_empty: vec![BTreeSet::new(); cols],
            sppf: Sppf::new(),
        }
    }

    fn enqueue(&mut self, col: usize, item: Item) {
        if self.seen[col].insert(item) {
            self.chart[col].push(item);
            if let Some(&Sym::Nt(next_nt)) = self.cfg.rules[item.rule].rhs.get(item.dot) {
                self.waiting[col].entry(next_nt).or_default().push(item);
            }
        }
    }

    fn advance(&mut self, item: Item, split: usize, end: usize, right_node: usize) {
        let rule = &self.cfg.rules[item.rule];
        let next_dot = item.dot + 1;
        let rhs_len = rule.rhs.len();
        if rhs_len == 1 {
            self.sppf.add_packed(
                SppfKey::Symbol(Sym::Nt(rule.lhs), item.origin, end),
                Packed {
                    rule: item.rule,
                    dot: 1,
                    split,
                    left: None,
                    right: Some(right_node),
                },
            );
        } else if next_dot > 1 {
            let left_key = if item.dot == 1 {
                SppfKey::Symbol(rule.rhs[0], item.origin, split)
            } else {
                SppfKey::Intermediate(item.rule, item.dot, item.origin, split)
            };
            let left_node = self.sppf.intern(left_key);
            let target_key = if next_dot == rhs_len {
                SppfKey::Symbol(Sym::Nt(rule.lhs), item.origin, end)
            } else {
                SppfKey::Intermediate(item.rule, next_dot, item.origin, end)
            };
            self.sppf.add_packed(
                target_key,
                Packed {
                    rule: item.rule,
                    dot: next_dot,
                    split,
                    left: Some(left_node),
                    right: Some(right_node),
                },
            );
        }
        self.enqueue(
            end,
            Item {
                rule: item.rule,
                dot: next_dot,
                origin: item.origin,
            },
        );
    }

    fn step_item(&mut self, col: usize, item: Item) {
        let rule = &self.cfg.rules[item.rule];
        if item.dot == rule.rhs.len() {
            if rule.rhs.is_empty() {
                self.sppf.add_packed(
                    SppfKey::Symbol(Sym::Nt(rule.lhs), col, col),
                    Packed {
                        rule: item.rule,
                        dot: 0,
                        split: col,
                        left: None,
                        right: None,
                    },
                );
            }
            if item.origin == col {
                self.completed_empty[col].insert(rule.lhs);
            }
            let w = self
                .sppf
                .intern(SppfKey::Symbol(Sym::Nt(rule.lhs), item.origin, col));
            let waiters = self.waiting[item.origin]
                .get(&rule.lhs)
                .cloned()
                .unwrap_or_default();
            for parent in waiters {
                self.advance(parent, item.origin, col, w);
            }
        } else {
            match rule.rhs[item.dot] {
                Sym::Nt(next_nt) => {
                    if self.predicted[col].insert(next_nt) {
                        for &rule_id in &self.cfg.rules_by_lhs[next_nt] {
                            self.enqueue(
                                col,
                                Item {
                                    rule: rule_id,
                                    dot: 0,
                                    origin: col,
                                },
                            );
                        }
                    }
                    if self.completed_empty[col].contains(&next_nt) {
                        let w = self
                            .sppf
                            .intern(SppfKey::Symbol(Sym::Nt(next_nt), col, col));
                        self.advance(item, col, col, w);
                    }
                }
                Sym::Term(expected) => {
                    if col < self.tokens.len() && self.tokens[col] == expected {
                        let w =
                            self.sppf
                                .intern(SppfKey::Symbol(Sym::Term(expected), col, col + 1));
                        self.advance(item, col, col + 1, w);
                    }
                }
            }
        }
    }
}

/// Parses `tokens` from `start_nt` and returns whether it has 0, 1, or >=2 derivations.
#[must_use]
pub fn parse_count(cfg: &Cfg, start_nt: usize, tokens: &[usize]) -> ParseCount {
    let mut state = EarleyState::new(cfg, tokens);
    state.predicted[0].insert(start_nt);
    for &rule_id in &cfg.rules_by_lhs[start_nt] {
        state.enqueue(
            0,
            Item {
                rule: rule_id,
                dot: 0,
                origin: 0,
            },
        );
    }

    let mut furthest = 0usize;
    for col in 0..=tokens.len() {
        if !state.chart[col].is_empty() {
            furthest = col;
        }
        let mut idx = 0usize;
        while idx < state.chart[col].len() {
            let item = state.chart[col][idx];
            idx += 1;
            state.step_item(col, item);
        }
    }

    let root_key = SppfKey::Symbol(Sym::Nt(start_nt), 0, tokens.len());
    let Some(&root_id) = state.sppf.index.get(&root_key) else {
        return ParseCount::Rejected {
            furthest_token: furthest,
        };
    };
    if state.sppf.nodes[root_id].packed.is_empty() {
        return ParseCount::Rejected {
            furthest_token: furthest,
        };
    }

    let mut memo = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    let count = count_derivations(&state.sppf, root_id, &mut visiting, &mut memo);
    if count <= 1 {
        ParseCount::Unique
    } else {
        let witness = describe_ambiguity(cfg, &state.sppf, root_id, tokens);
        ParseCount::Ambiguous { witness }
    }
}

fn count_derivations(
    sppf: &Sppf,
    node_id: usize,
    visiting: &mut BTreeSet<usize>,
    memo: &mut BTreeMap<usize, u8>,
) -> u8 {
    if matches!(sppf.nodes[node_id].key, SppfKey::Symbol(Sym::Term(_), _, _)) {
        return 1;
    }
    if visiting.contains(&node_id) {
        return 2;
    }
    if let Some(&cached) = memo.get(&node_id) {
        return cached;
    }
    visiting.insert(node_id);
    let mut total = 0u8;
    for packed in &sppf.nodes[node_id].packed {
        let left = packed
            .left
            .map_or(1, |id| count_derivations(sppf, id, visiting, memo));
        let right = packed
            .right
            .map_or(1, |id| count_derivations(sppf, id, visiting, memo));
        total = total.saturating_add(left.saturating_mul(right)).min(2);
        if total >= 2 {
            break;
        }
    }
    visiting.remove(&node_id);
    memo.insert(node_id, total);
    total
}

fn describe_ambiguity(cfg: &Cfg, sppf: &Sppf, root_id: usize, tokens: &[usize]) -> String {
    let mut seen = BTreeSet::new();
    let mut stack = vec![root_id];
    while let Some(node_id) = stack.pop() {
        if !seen.insert(node_id) {
            continue;
        }
        let node = &sppf.nodes[node_id];
        if node.packed.len() >= 2 {
            let (label, start, end) = match node.key {
                SppfKey::Symbol(sym, s, e) => (cfg.sym_label(sym), s, e),
                SppfKey::Intermediate(rule, dot, s, e) => {
                    (format!("{} (dot {dot})", cfg.format_rule(rule)), s, e)
                }
            };
            let span_text: Vec<String> = tokens[start..end]
                .iter()
                .map(|&tid| cfg.term_label(tid))
                .collect();
            let choices: Vec<String> = node
                .packed
                .iter()
                .take(2)
                .map(|p| {
                    format!(
                        "[{}] split={} ({})",
                        cfg.format_rule(p.rule),
                        p.split,
                        cfg.rules[p.rule].origin
                    )
                })
                .collect();
            return format!(
                "{label} over tokens[{start}..{end}] ({}) has {} derivations: {} vs {}",
                span_text.join(" "),
                node.packed.len(),
                choices[0],
                choices[1]
            );
        }
        for packed in &node.packed {
            if let Some(id) = packed.right {
                stack.push(id);
            }
            if let Some(id) = packed.left {
                stack.push(id);
            }
        }
    }
    "cyclic derivation in SPPF".to_owned()
}
