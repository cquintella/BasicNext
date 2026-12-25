// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The breakpoints a client sets: which lines hold a statement, and how a
//! source is filed (ide-tooling.md).

use super::MAX_SOURCE_BYTES;
use bn_frontend::prepare::Prepared;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

/// The breakpoint keys of each source of the program: the canonical path the
/// loader resolved (the key [`breakpoint_response`] files under) and, for the
/// entry module, the path `launch` named.
pub(super) fn breakpoint_keys(
    prepared: &Prepared,
    entry: &str,
) -> HashMap<bn_source::SourceId, Vec<String>> {
    prepared
        .graph
        .modules
        .iter()
        .map(|module| {
            let mut keys = vec![module.path.to_string_lossy().into_owned()];
            if module.id == prepared.graph.root && keys[0] != entry {
                keys.push(entry.to_owned());
            }
            (module.source.source_id, keys)
        })
        .collect()
}

fn text(key: &str) -> String {
    bn_catalog::text("protocol", key).to_owned()
}

/// A `setBreakpoints` path as breakpoints are filed: canonical, as the loader
/// names the module, when the file exists.
fn breakpoint_key(path: &str) -> String {
    std::fs::canonicalize(path).map_or_else(
        |_| path.to_owned(),
        |path| path.to_string_lossy().into_owned(),
    )
}

pub(super) fn breakpoint_response(
    message: &Value,
    registry: &mut HashMap<String, BTreeSet<u64>>,
) -> Value {
    let arguments = message.get("arguments").and_then(Value::as_object);
    let source = arguments
        .and_then(|arguments| arguments.get("source"))
        .and_then(Value::as_object)
        .and_then(|source| source.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("<unknown>")
        .to_owned();
    let requested = arguments
        .and_then(|arguments| arguments.get("breakpoints"))
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(|point| point.get("line").and_then(Value::as_u64))
                .filter(|line| *line > 0)
                .take(1024)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let executable = bn_frontend::module_graph::read_source_text(std::path::Path::new(&source))
        .ok()
        .flatten()
        .and_then(|text| executable_lines_from_source(&text, source.clone()).ok());
    let accepted = requested
        .iter()
        .copied()
        .filter(|line| executable.as_ref().is_none_or(|lines| lines.contains(line)))
        .collect::<BTreeSet<_>>();
    registry.insert(breakpoint_key(&source), accepted.clone());
    json!({"breakpoints": requested.into_iter().map(|line| {
        let verified = executable.as_ref().is_some_and(|lines| lines.contains(&line));
        let message = if verified {
            text("debug.breakpoint_mapped")
        } else if executable.is_some() {
            text("debug.breakpoint_not_executable")
        } else {
            text("debug.breakpoint_no_source")
        };
        json!({"verified": verified, "line": line, "message": message})
    }).collect::<Vec<_>>()})
}

pub(super) fn executable_lines_from_source(
    source: &str,
    name: String,
) -> Result<BTreeSet<u64>, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(text("debug.source_too_long"));
    }
    let tokens = bn_frontend::lexer::lex(&bn_source::SourceFile::new(name.clone(), source))
        .map_err(|error| error.message)?;
    let program = bn_frontend::parser::parse_named(&tokens, name).map_err(|error| error.message)?;
    let mut lines = BTreeSet::new();
    for item in program.items {
        if let bn_frontend::ast::Item::Declaration { statements, .. } = item {
            collect_statement_lines(&statements, &mut lines);
        }
    }
    Ok(lines)
}

fn collect_statement_lines(statements: &[bn_frontend::ast::Statement], lines: &mut BTreeSet<u64>) {
    for statement in statements {
        let span = match statement {
            bn_frontend::ast::Statement::If {
                span,
                branches,
                otherwise,
            } => {
                for branch in branches {
                    collect_statement_lines(&branch.body.statements, lines);
                }
                if let Some(block) = otherwise {
                    collect_statement_lines(&block.statements, lines);
                }
                *span
            }
            bn_frontend::ast::Statement::While { span, body, .. }
            | bn_frontend::ast::Statement::Repeat { span, body, .. }
            | bn_frontend::ast::Statement::For { span, body, .. } => {
                collect_statement_lines(&body.statements, lines);
                *span
            }
            bn_frontend::ast::Statement::MemberFunction { span, body, .. } => {
                if let Some(block) = body {
                    collect_statement_lines(&block.statements, lines);
                }
                *span
            }
            bn_frontend::ast::Statement::Binding { span, .. }
            | bn_frontend::ast::Statement::Destructuring { span, .. }
            | bn_frontend::ast::Statement::Assignment { span, .. }
            | bn_frontend::ast::Statement::Return { span, .. }
            | bn_frontend::ast::Statement::Print { span, .. }
            | bn_frontend::ast::Statement::Input { span, .. }
            | bn_frontend::ast::Statement::ClearScreen { span, .. }
            | bn_frontend::ast::Statement::Beep { span, .. }
            | bn_frontend::ast::Statement::Release { span, .. }
            | bn_frontend::ast::Statement::Stop { span, .. }
            | bn_frontend::ast::Statement::Control { span, .. }
            | bn_frontend::ast::Statement::Call { span, .. } => *span,
        };
        if let Ok(line) = u64::try_from(span.start().line) {
            lines.insert(line);
        }
    }
}
