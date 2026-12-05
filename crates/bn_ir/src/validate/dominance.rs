// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The dominator tree of a function's reachable blocks. Each value of the IR
//! is defined by one instruction, so a value is defined on every path to a
//! block exactly when its defining block dominates that block: the check
//! needs no per-block set of defined values.
//!
//! Built with the iterative algorithm of Cooper, Harvey and Kennedy ("A
//! Simple, Fast Dominance Algorithm", 2001) over reverse postorder; a query
//! is two comparisons of the tree's preorder interval.

/// Marks a block with no immediate dominator yet, or an unreachable one.
const UNDEFINED: usize = usize::MAX;

/// Who dominates whom among the reachable blocks of one function.
pub(super) struct Dominators {
    /// Preorder number of each block in the dominator tree.
    enter: Vec<usize>,
    /// Largest preorder number in each block's subtree.
    leave: Vec<usize>,
    reachable: Vec<bool>,
}

impl Dominators {
    /// `successors[b]` and `predecessors[b]` list the edges of block `b`;
    /// `reachable` marks the blocks reachable from `entry`.
    pub(super) fn new(
        entry: usize,
        successors: &[Vec<usize>],
        predecessors: &[Vec<usize>],
        reachable: &[bool],
    ) -> Self {
        let count = successors.len();
        let order = reverse_postorder(entry, successors);
        let mut rank = vec![UNDEFINED; count];
        for (position, &block) in order.iter().enumerate() {
            rank[block] = position;
        }
        let mut idom = vec![UNDEFINED; count];
        idom[entry] = entry;
        let mut changed = true;
        while changed {
            changed = false;
            for &block in order.iter().skip(1) {
                let mut new_idom = UNDEFINED;
                for &predecessor in &predecessors[block] {
                    if idom[predecessor] == UNDEFINED {
                        continue;
                    }
                    new_idom = if new_idom == UNDEFINED {
                        predecessor
                    } else {
                        intersect(predecessor, new_idom, &idom, &rank)
                    };
                }
                if new_idom != UNDEFINED && idom[block] != new_idom {
                    idom[block] = new_idom;
                    changed = true;
                }
            }
        }

        let mut children = vec![Vec::new(); count];
        for &block in order.iter().skip(1) {
            if idom[block] != UNDEFINED {
                children[idom[block]].push(block);
            }
        }
        let mut enter = vec![UNDEFINED; count];
        let mut leave = vec![UNDEFINED; count];
        let mut clock = 0;
        // Iterative preorder walk: (block, next child to visit).
        let mut stack = vec![(entry, 0usize)];
        enter[entry] = clock;
        while let Some((block, next)) = stack.pop() {
            if let Some(&child) = children[block].get(next) {
                stack.push((block, next + 1));
                clock += 1;
                enter[child] = clock;
                stack.push((child, 0));
            } else {
                leave[block] = clock;
            }
        }
        Self {
            enter,
            leave,
            reachable: reachable.to_vec(),
        }
    }

    /// Whether `dominator` dominates `block` (a block dominates itself).
    /// An unreachable block dominates nothing and is dominated by nothing.
    pub(super) fn dominates(&self, dominator: usize, block: usize) -> bool {
        self.reachable.get(dominator).copied().unwrap_or(false)
            && self.reachable.get(block).copied().unwrap_or(false)
            && self.enter[dominator] != UNDEFINED
            && self.enter[block] != UNDEFINED
            && self.enter[dominator] <= self.enter[block]
            && self.enter[block] <= self.leave[dominator]
    }
}

fn intersect(mut left: usize, mut right: usize, idom: &[usize], rank: &[usize]) -> usize {
    while left != right {
        while rank[left] > rank[right] {
            left = idom[left];
        }
        while rank[right] > rank[left] {
            right = idom[right];
        }
    }
    left
}

/// The blocks reachable from `entry`, in reverse postorder (iterative).
fn reverse_postorder(entry: usize, successors: &[Vec<usize>]) -> Vec<usize> {
    let mut visited = vec![false; successors.len()];
    let mut postorder = Vec::with_capacity(successors.len());
    let mut stack = vec![(entry, 0usize)];
    visited[entry] = true;
    while let Some((block, next)) = stack.pop() {
        if let Some(&target) = successors[block].get(next) {
            stack.push((block, next + 1));
            if !visited[target] {
                visited[target] = true;
                stack.push((target, 0));
            }
        } else {
            postorder.push(block);
        }
    }
    postorder.reverse();
    postorder
}

/// Where each value of a function is defined, and which blocks see it.
pub(super) struct Availability<'a> {
    /// The block of the one instruction that defines each value.
    pub(super) definitions: &'a std::collections::HashMap<crate::ValueId, usize>,
    pub(super) dominators: Dominators,
}

impl Availability<'_> {
    /// Whether `value` is defined on every path that enters `block`: its
    /// defining block strictly dominates `block`.
    pub(super) fn at_entry(&self, value: crate::ValueId, block: usize) -> bool {
        self.definitions
            .get(&value)
            .is_some_and(|&home| home != block && self.dominators.dominates(home, block))
    }

    /// Whether `value` is defined on every path that leaves `block`: defined
    /// in it, or in a block that dominates it.
    pub(super) fn through(&self, value: crate::ValueId, block: usize) -> bool {
        self.definitions
            .get(&value)
            .is_some_and(|&home| self.dominators.dominates(home, block))
    }
}

#[cfg(test)]
#[path = "dominance_tests.rs"]
mod tests;
