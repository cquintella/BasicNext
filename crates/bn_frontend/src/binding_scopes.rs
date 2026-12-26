// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where each local binding of a program can be named (0.7.md, "No
//! shadowing"): from the end of its declaration to the end of its block. The
//! IR keeps the slot of a binding after its block, so a debugger asks here
//! which ones the statement it is paused at can name.

use std::collections::HashMap;

use bn_ir::SymbolId;

use crate::ast::{Block, Expression, Item, Statement};
use crate::lowering::ir_symbol_id;
use crate::module_graph::ModuleGraph;
use crate::semantic::SemanticModel;
use crate::source::{SourceId, Span};
use crate::tested_names::{only_untaken_path_continues, usable};

/// The offsets from which and up to which a binding can be named.
type Reach = (usize, usize);

/// The reach of every local binding of a program.
#[derive(Debug, Default)]
pub struct BindingScopes {
    reach: HashMap<(SourceId, SymbolId), Reach>,
}

impl BindingScopes {
    /// The scopes of the modules of `graph`, whose models are `models`.
    #[must_use]
    pub fn new(graph: &ModuleGraph, models: &[SemanticModel]) -> Self {
        let mut scopes = Self::default();
        for (module, model) in graph.modules.iter().zip(models) {
            let mut declared = HashMap::new();
            for item in &module.program.items {
                if let Item::Declaration {
                    statements, span, ..
                } = item
                {
                    collect(statements, *span, &mut declared);
                }
            }
            scopes
                .reach
                .extend(model.symbols.iter().filter_map(|symbol| {
                    let reach = declared.get(&symbol.span)?;
                    let key = (symbol.span.start().source_id, ir_symbol_id(symbol.id));
                    Some((key, *reach))
                }));
        }
        scopes
    }

    /// Whether the statement at `span` can name `symbol`. A parameter and
    /// `SELF` belong to the whole function and have no entry.
    #[must_use]
    pub fn reaches(&self, symbol: SymbolId, span: Span) -> bool {
        let at = span.start();
        self.reach
            .get(&(at.source_id, symbol))
            .is_none_or(|(from, to)| (*from..*to).contains(&at.offset))
    }
}

/// Records the names `condition` leaves where its value is `truth`.
fn declare(condition: &Expression, truth: bool, reach: Reach, declared: &mut HashMap<Span, Reach>) {
    declared.extend(
        usable(condition, truth)
            .iter()
            .map(|name| (name.span, reach)),
    );
}

/// Records the bindings `statements` declare in the block at `block`.
fn collect(statements: &[Statement], block: Span, declared: &mut HashMap<Span, Reach>) {
    let to = block.end().offset;
    let inner = |body: &Block, declared: &mut HashMap<Span, Reach>| {
        collect(&body.statements, body.span, declared);
    };
    for statement in statements {
        match statement {
            Statement::Binding {
                span,
                additional_name_spans,
                ..
            } => {
                let reach = (span.end().offset, to);
                declared.insert(*span, reach);
                declared.extend(additional_name_spans.iter().map(|name| (*name, reach)));
            }
            Statement::Destructuring { bindings, span, .. } => {
                let reach = (span.end().offset, to);
                declared.extend(bindings.iter().map(|binding| (binding.span, reach)));
            }
            Statement::For { header, body, .. } => {
                let reach = (body.span.start().offset, body.span.end().offset);
                declared.insert(header.binding_span(), reach);
                inner(body, declared);
            }
            Statement::If {
                branches,
                otherwise,
                span,
            } => {
                // A name of `IS T AS name` belongs to the branch, or to what
                // follows it when the test did not hold.
                let after = if only_untaken_path_continues(branches, otherwise.is_some()) {
                    to
                } else {
                    span.end().offset
                };
                for branch in branches {
                    let body = branch.body.span;
                    let within = (body.start().offset, body.end().offset);
                    declare(&branch.condition, true, within, declared);
                    declare(&branch.condition, false, (within.1, after), declared);
                }
                for body in branches.iter().map(|branch| &branch.body).chain(otherwise) {
                    inner(body, declared);
                }
            }
            Statement::While {
                condition, body, ..
            } => {
                let within = (body.span.start().offset, body.span.end().offset);
                declare(condition, true, within, declared);
                inner(body, declared);
            }
            Statement::Repeat { body, .. }
            | Statement::MemberFunction {
                body: Some(body), ..
            } => inner(body, declared),
            _ => {}
        }
    }
}
