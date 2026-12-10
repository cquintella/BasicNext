//! Control-flow edges and reachability for IR validation.

use super::{Diagnostic, Terminator, invalid_ir};
use crate::BasicBlock;
use bn_source::Span;

pub(super) fn validate_successor_bounds(
    block: &BasicBlock,
    block_count: u32,
    span: Span,
) -> Result<(), Diagnostic> {
    let targets = block_successors(&block.terminator);
    if targets.iter().any(|target| *target >= block_count) {
        return Err(invalid_ir(
            "terminator references a basic block that does not exist",
            span,
        ));
    }
    Ok(())
}

pub(super) fn block_successors(terminator: &Terminator) -> Vec<u32> {
    match terminator {
        Terminator::Jump { target } => vec![target.0],
        Terminator::Branch {
            then_block,
            else_block,
            ..
        } => vec![then_block.0, else_block.0],
        Terminator::Return { .. } | Terminator::Stop { .. } => Vec::new(),
    }
}

pub(super) fn reachable_blocks(entry: usize, successors: &[Vec<u32>]) -> Vec<bool> {
    let mut reachable = vec![false; successors.len()];
    let mut pending = vec![entry];
    while let Some(index) = pending.pop() {
        if reachable[index] {
            continue;
        }
        reachable[index] = true;
        pending.extend(
            successors[index]
                .iter()
                .filter_map(|target| usize::try_from(*target).ok()),
        );
    }
    reachable
}
