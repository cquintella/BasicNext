// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The breakpoints a client sets: which lines hold a statement, and how a
//! source is filed (ide-tooling.md).

use super::MAX_SOURCE_BYTES;
use super::conditions::{Arrival, Breakpoint};
use super::evaluation::cut_at;
use super::views::MessageList;
use bn_frontend::prepare::Prepared;
use bn_interp::DebugPause;
use bn_limits::debug::{BREAKPOINTS_BYTES, REFUSAL_BYTES};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Mutex;

/// The breakpoints of a source, by line.
type Points = BTreeMap<u64, Breakpoint>;
/// The breakpoints of each source, by its key.
pub(super) type Registry = HashMap<String, Points>;

/// The most breakpoints one source holds.
const BREAKPOINTS_MAX: usize = 1024;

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

/// The bytes the breakpoints of every source take.
fn bytes_kept(registry: &Registry) -> usize {
    let points = registry.values().flat_map(BTreeMap::values);
    let points: usize = points.map(Breakpoint::bytes).sum();
    points + registry.keys().map(String::len).sum::<usize>()
}

/// Why `line` takes no breakpoint beside those of its source.
fn place_refusal(line: u64, accepted: &Points) -> Option<String> {
    if line == 0 {
        Some(text("debug.breakpoint_without_line"))
    } else if accepted.contains_key(&line) {
        Some(text("debug.breakpoint_repeated"))
    } else if accepted.len() == BREAKPOINTS_MAX {
        Some(bn_catalog::fill(
            "protocol",
            "debug.breakpoints_of_source",
            &[("limit", &BREAKPOINTS_MAX)],
        ))
    } else {
        None
    }
}

/// Files the breakpoints of a request and answers each, in its order. An error
/// is the reason the request fails, which leaves `registry` as it was.
pub(super) fn breakpoint_response(
    message: &Value,
    registry: &mut Registry,
) -> Result<Value, String> {
    let arguments = message.get("arguments");
    let source = arguments
        .and_then(|arguments| arguments.get("source"))
        .and_then(|source| source.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("<unknown>")
        .to_owned();
    // Opening a pipe would wait for its writer, and the session with it.
    let executable = std::fs::metadata(&source)
        .is_ok_and(|entry| entry.is_file())
        .then(|| bn_frontend::module_graph::read_source_text(Path::new(&source)))
        .and_then(Result::ok)
        .flatten()
        .and_then(|text| executable_lines_from_source(&text, source.clone()).ok());
    let key = breakpoint_key(&source);
    let before = registry.remove(&key);
    let mut kept = bytes_kept(registry) + key.len();
    let mut accepted = Points::new();
    let mut answers = MessageList::default();
    let points = arguments
        .and_then(|arguments| arguments.get("breakpoints"))
        .and_then(Value::as_array);
    for point in points.into_iter().flatten() {
        let line = point.get("line").and_then(Value::as_u64).unwrap_or(0);
        let asked = place_refusal(line, &accepted).map_or_else(|| Breakpoint::new(point), Err);
        let (verified, message) = match (asked, &executable) {
            (Err(refusal), _) => (false, cut_at(refusal, REFUSAL_BYTES)),
            (Ok(_), Some(lines)) if !lines.contains(&line) => {
                (false, text("debug.breakpoint_not_executable"))
            }
            (Ok(breakpoint), _) if kept + breakpoint.bytes() > BREAKPOINTS_BYTES => (
                false,
                bn_catalog::fill(
                    "protocol",
                    "debug.breakpoints_full",
                    &[("limit", &BREAKPOINTS_BYTES)],
                ),
            ),
            (Ok(mut breakpoint), lines) => {
                kept += breakpoint.bytes();
                if let Some(before) = before.as_ref().and_then(|points| points.get(&line)) {
                    breakpoint.keep_count(before);
                }
                accepted.insert(line, breakpoint);
                match lines {
                    Some(_) => (true, text("debug.breakpoint_mapped")),
                    None => (false, text("debug.breakpoint_no_source")),
                }
            }
        };
        if !answers.push(json!({"verified": verified, "line": line, "message": message})) {
            registry.extend(before.map(|points| (key, points)));
            return Err(text("debug.breakpoints_unanswered"));
        }
    }
    if !accepted.is_empty() {
        registry.insert(key, accepted);
    }
    Ok(json!({"breakpoints": answers.into_values()}))
}

/// What the program does at `span`, which it just came to: a breakpoint filed
/// under one of the `keys` of the source decides.
pub(super) fn arrive(
    registry: &Mutex<Registry>,
    keys: &[String],
    span: bn_source::Span,
    prepared: &Prepared,
    pause: &dyn DebugPause,
) -> Arrival {
    let (Ok(line), Ok(mut registry)) = (u64::try_from(span.start().line), registry.lock()) else {
        return Arrival::Pass;
    };
    let Some(key) = keys.iter().find(|key| {
        registry
            .get(*key)
            .is_some_and(|points| points.contains_key(&line))
    }) else {
        return Arrival::Pass;
    };
    registry
        .get_mut(key)
        .and_then(|points| points.get_mut(&line))
        .map_or(Arrival::Pass, |point| point.arrive(span, prepared, pause))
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
                    insert_line(lines, branch.condition.span);
                    collect_statement_lines(&branch.body.statements, lines);
                }
                if let Some(block) = otherwise {
                    collect_statement_lines(&block.statements, lines);
                }
                *span
            }
            // A loop that tests at its end does nothing at its first line.
            bn_frontend::ast::Statement::Repeat {
                body, condition, ..
            } => {
                collect_statement_lines(&body.statements, lines);
                condition.span
            }
            bn_frontend::ast::Statement::While { span, body, .. }
            | bn_frontend::ast::Statement::For { span, body, .. } => {
                collect_statement_lines(&body.statements, lines);
                *span
            }
            bn_frontend::ast::Statement::MemberFunction { body, .. } => {
                if let Some(block) = body {
                    collect_statement_lines(&block.statements, lines);
                }
                continue;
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
        insert_line(lines, span);
    }
}

fn insert_line(lines: &mut BTreeSet<u64>, span: bn_source::Span) {
    if let Ok(line) = u64::try_from(span.start().line) {
        lines.insert(line);
    }
}
