// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared interactive turn execution coordinator.
//!
//! Coordinates compilation, execution, variable tracking, and turn commitment
//! for multi-turn interactive environments (such as the Jupyter session server
//! in `bni` and the interactive terminal REPL in `bnr`).

pub use bn_core_text::output_tail::OUTPUT_TAIL_BYTES;
use bn_core_text::output_tail::{OutputTail, TakenOutput};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufReader, Read, Write};

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_frontend::{LAST_VALUE, SessionAccumulator, SubmissionKind};
use bn_interp::session::InteractiveSession;
use bn_ir::SymbolId;
use bn_source::{Position, Revision, SourceFile, SourceId, Span};
use bn_types::{RUNTIME_DIMENSION, Type};
use bn_value::Value;

/// Result of a successfully executed interactive turn.
#[derive(Clone, Debug)]
pub struct TurnSuccess {
    /// Process exit code returned by the turn execution (0 for normal completion).
    pub exit_code: u8,
    /// Standard output captured during the turn execution.
    pub stdout: String,
    /// Rendered string representation of the expression result or printed output, if any.
    pub result_value: Option<String>,
    /// Display name of the expression result type, if the submission was an expression.
    pub result_type: Option<String>,
    /// Raw evaluated value returned by the execution, if available.
    pub returned_value: Option<Value>,
    /// Variables updated or introduced during this turn.
    pub updated_variables: BTreeMap<String, Value>,
    /// Classification of the submission (e.g. Expression, Statement, Declaration).
    pub submission_kind: SubmissionKind,
    /// Carried variables the turn released because it defined their type again
    /// (ide-tooling.md, "Interactive sessions"); a host reports each by name.
    pub released: Vec<String>,
}

/// Outcome of attempting to execute an interactive turn.
#[derive(Debug)]
pub enum TurnOutcome {
    /// Turn compiled and executed to completion.
    Success(TurnSuccess),
    /// Turn failed at compilation (parsing, semantic check, IR lowering).
    CompilationFailure(Diagnostic),
    /// Turn compiled successfully but failed during evaluation.
    RuntimeFailure {
        /// Standard output produced before the runtime error occurred.
        stdout: String,
        /// The runtime diagnostic describing the failure.
        diagnostic: Diagnostic,
    },
}

/// Unified interactive turn execution coordinator.
#[derive(Debug)]
pub struct InteractiveCoordinator;

impl InteractiveCoordinator {
    /// Executes a single interactive turn with empty input and internal stdout capture.
    pub fn execute_turn(
        accumulator: &mut SessionAccumulator,
        session: &mut InteractiveSession,
        source: &str,
    ) -> TurnOutcome {
        Self::execute_turn_with_io(accumulator, session, source, io::empty(), Vec::new())
    }

    /// Executes a single interactive turn using the provided input reader and output writer.
    pub fn execute_turn_with_io<R: Read, W: Write>(
        accumulator: &mut SessionAccumulator,
        session: &mut InteractiveSession,
        source: &str,
        input: R,
        mut output: W,
    ) -> TurnOutcome {
        let prepared_sub = match accumulator.compile_submission(source) {
            Ok(sub) => sub,
            Err(diag) => return TurnOutcome::CompilationFailure(diag),
        };

        // A CLASS is not defined again while a carried value reaches one of
        // its objects; the session stays as it was (ide-tooling.md,
        // "Interactive sessions"; BDFL decision, 2026-11-27).
        if prepared_sub.kind == SubmissionKind::Declaration
            && let Some(diagnostic) = class_in_use(accumulator, session, source)
        {
            return TurnOutcome::CompilationFailure(diagnostic);
        }

        if let Some(refused) = load_turn_providers(&prepared_sub.prepared, session) {
            return refused;
        }

        // A name the turn defines again starts afresh: its earlier value is
        // not restored (ide-tooling.md, "Interactive sessions").
        for name in accumulator.redefined() {
            session.remove_variable(name);
        }

        if prepared_sub.kind == SubmissionKind::Expression && !reads_underscore(source) {
            session.remove_variable("_");
        }

        let mut var_symbol_map = HashMap::new();
        if let Some(model) = prepared_sub.prepared.root_model() {
            for sym in &model.symbols {
                var_symbol_map.insert(sym.name.clone(), SymbolId::from_raw(sym.id.value()));
            }
        }

        // The program's output reaches `output` as it is written (a prompt is
        // shown before INPUT reads), and the turn keeps a copy of it.
        let mut tee = Tee {
            copy: OutputTail::new(),
            output: &mut output,
        };
        let exec_res = session.execute_submission(
            &prepared_sub.prepared.validated,
            &var_symbol_map,
            &mut BufReader::new(input),
            &mut tee,
        );
        let stdout = held_text(tee.copy.take());

        match exec_res {
            Err(mut diag) => {
                // Reported in the turn as typed, not in the program the
                // session built around it.
                if let Some(locator) = &prepared_sub.locator {
                    locator.locate(&mut diag);
                }
                TurnOutcome::RuntimeFailure {
                    stdout,
                    diagnostic: diag,
                }
            }
            Ok(res) => {
                let new_var_types = turn_bindings(
                    accumulator,
                    session,
                    &prepared_sub.prepared,
                    &res.updated_variables,
                    &res.declared_dimensions,
                );
                accumulator.commit_turn(source, new_var_types);
                let released = if prepared_sub.kind == SubmissionKind::Declaration {
                    release_replaced_types(accumulator, session)
                } else {
                    Vec::new()
                };

                let result_type = if prepared_sub.kind == SubmissionKind::Expression {
                    prepared_sub.prepared.root_model().and_then(|m| {
                        m.expressions
                            .last()
                            .map(|e| bn_frontend::semantic::display(&e.ty))
                    })
                } else {
                    None
                };

                let result_value = if prepared_sub.kind == SubmissionKind::Expression {
                    res.updated_variables
                        .get("_")
                        .map(bn_interp::render_pub)
                        .or_else(|| {
                            if stdout.is_empty() {
                                None
                            } else {
                                Some(stdout.trim_end_matches(['\r', '\n']).to_string())
                            }
                        })
                } else {
                    None
                };

                TurnOutcome::Success(TurnSuccess {
                    exit_code: res.exit_code,
                    stdout,
                    result_value,
                    result_type,
                    returned_value: res.returned_value,
                    updated_variables: res.updated_variables,
                    submission_kind: prepared_sub.kind,
                    released,
                })
            }
        }
    }
}

/// Loads the dynamic providers of the libraries `prepared` calls, so a library
/// a turn imports runs through its provider as under `bni run`. The load comes
/// before the turn changes the session: a refusal is the turn's outcome and
/// leaves the session as it was.
fn load_turn_providers(
    prepared: &bn_frontend::prepare::Prepared,
    session: &mut InteractiveSession,
) -> Option<TurnOutcome> {
    let refusal = crate::dynamic_providers::load_session_providers(prepared, session).err()?;
    Some(TurnOutcome::RuntimeFailure {
        stdout: String::new(),
        diagnostic: bn_interp::runtime_error(
            bn_diag::DiagId::LIBRARY_LOAD_REFUSED,
            refusal.to_string(),
            bn_source::Span::unknown(),
        ),
    })
}

/// Writes through to `output`, flushing each write, and keeps a copy.
struct Tee<'a, W: Write> {
    copy: OutputTail,
    output: &'a mut W,
}

impl<W: Write> Write for Tee<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.write_all(bytes)?;
        self.output.flush()?;
        self.copy.push(false, bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

/// The type, in source syntax, of each variable the turn left bound; records
/// which are constants and forgets the turn's symbols that did not survive.
fn turn_bindings(
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
    prepared: &bn_frontend::prepare::Prepared,
    updated: &BTreeMap<String, Value>,
    declared: &BTreeMap<String, Vec<Vec<usize>>>,
) -> BTreeMap<String, String> {
    let mut types = BTreeMap::new();
    let Some(model) = prepared.root_model() else {
        return types;
    };
    let top_level = top_level_bindings(prepared.root_program());
    for (name, value) in updated {
        // A loop counter or a block's binding is not a session binding.
        if !top_level.contains(name.as_str()) {
            session.forget_variable(name);
            continue;
        }
        if let Some(sym) = model.symbols.iter().rev().find(|s| &s.name == name) {
            accumulator.set_variable_constant(name, sym.constant);
            // A turn that only carries the variable evaluates nothing for it.
            let held = (name == LAST_VALUE).then(|| held_dimensions(&sym.ty, value));
            if let Some(evaluated) = declared.get(name).or(held.as_ref()) {
                let text =
                    bn_frontend::semantic::carried_type_text(&sym.ty, &prepared.graph, evaluated);
                accumulator.set_evaluated_type(name, text);
            } else if accumulator.redefined().contains(name) {
                accumulator.set_evaluated_type(name, None);
            }
            types.insert(
                name.clone(),
                bn_frontend::semantic::source_type_text(&sym.ty, &prepared.graph),
            );
        }
    }
    for sym in &model.symbols {
        if !updated.contains_key(&sym.name) {
            accumulator.remove_variable(&sym.name);
        }
    }
    types
}

/// The dimensions of `value` for each vector of `ty`: no declaration gave the
/// lengths of the value of an expression turn. An empty vector has no row to
/// tell the later ones, which are 0, as are those of a vector not held.
fn held_dimensions(ty: &Type, value: &Value) -> Vec<Vec<usize>> {
    let members = match ty {
        Type::Alternative(members) => members.as_slice(),
        single => std::slice::from_ref(single),
    };
    members
        .iter()
        .filter_map(|member| match member {
            Type::Vector { dimensions, .. } if dimensions.contains(&RUNTIME_DIMENSION) => {
                let mut row = Some(value);
                Some(
                    dimensions
                        .iter()
                        .map(|written| {
                            let Some(Value::Vector(elements)) = row else {
                                return match *written {
                                    RUNTIME_DIMENSION => 0,
                                    length => usize::try_from(length).unwrap_or(0),
                                };
                            };
                            row = elements.first();
                            elements.len()
                        })
                        .collect(),
                )
            }
            _ => None,
        })
        .collect()
}

/// The names bound at the top level of the session entry function: the
/// bindings a session carries (ide-tooling.md, "Interactive sessions").
fn top_level_bindings(program: &bn_frontend::ast::Program) -> std::collections::BTreeSet<&str> {
    let mut names = std::collections::BTreeSet::new();
    for item in &program.items {
        let bn_frontend::ast::Item::Declaration {
            name, statements, ..
        } = item
        else {
            continue;
        };
        if name != bn_ir::names::SESSION_ENTRY {
            continue;
        }
        for statement in statements {
            if let bn_frontend::ast::Statement::Binding {
                name,
                additional_names,
                ..
            } = statement
            {
                names.insert(name.as_str());
                names.extend(additional_names.iter().map(String::as_str));
            }
        }
    }
    names
}

/// What frees each kind of holder named in `holders`, from the catalog: a
/// variable is defined again or released, `_` is replaced by another
/// expression turn, a `STATIC` field (`Class.field`) is assigned `NULL`.
fn release_help(holders: &[String]) -> String {
    let action_of = |holder: &String| {
        if holder == "_" {
            bn_catalog::text("session", "redefinition.release.underscore")
        } else if holder.contains('.') {
            bn_catalog::text("session", "redefinition.release.static")
        } else {
            bn_catalog::text("session", "redefinition.release.variable")
        }
    };
    let mut actions: Vec<&str> = Vec::new();
    for holder in holders {
        let action = action_of(holder);
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    bn_catalog::fill(
        "session",
        "redefinition.help",
        &[("actions", &actions.join("; "))],
    )
}

/// `SESSION_REDEFINITION_IN_USE` when the turn defines again a `CLASS` one of
/// whose objects a carried value reaches, at the turn's first character.
fn class_in_use(
    accumulator: &SessionAccumulator,
    session: &InteractiveSession,
    source: &str,
) -> Option<Diagnostic> {
    let (class, holders) = accumulator
        .replaced_classes()
        .into_iter()
        .map(|(class, family)| {
            let mut holders: Vec<String> = Vec::new();
            for member in &family {
                for holder in session.holders_of_class(member) {
                    if !holders.contains(&holder) {
                        holders.push(holder);
                    }
                }
            }
            (class, holders)
        })
        .find(|(_, holders)| !holders.is_empty())?;
    let offset = source.len() - source.trim_start().len();
    let leading = &source[..offset];
    let line = leading.matches('\n').count() + 1;
    let column = leading
        .rsplit('\n')
        .next()
        .map_or(0, |tail| tail.chars().count())
        + 1;
    let position = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset,
        line,
        column,
    };
    let diagnostic = Diagnostic::structured(
        DiagId::SESSION_REDEFINITION_IN_USE,
        vec![
            ("name".into(), class.into()),
            ("context".into(), holders.join(", ").into()),
            ("release".into(), release_help(&holders).into()),
        ],
        vec![Label {
            span: Span::new(position, position),
            style: LabelStyle::Primary,
            text: None,
        }],
    );
    // The schema (`name`, `context`, `release`) and the primary label are fixed here.
    Some(diagnostic.unwrap_or_else(|reason| unreachable!("{reason}")))
}

/// Releases the carried variables whose type names a declaration the turn
/// just defined again, and returns their names in order.
fn release_replaced_types(
    accumulator: &mut SessionAccumulator,
    session: &mut InteractiveSession,
) -> Vec<String> {
    let replaced = accumulator.redefined().clone();
    let names_a_replaced_type = |ty: &str| {
        ty.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| replaced.contains(word))
    };
    let released: Vec<String> = accumulator
        .variables()
        .iter()
        .filter(|(_, ty)| names_a_replaced_type(ty))
        .map(|(name, _)| name.clone())
        .collect();
    for name in &released {
        accumulator.remove_variable(name);
        session.remove_variable(name);
    }
    released
}

/// Whether an expression turn reads `_`, the previous expression's value.
fn reads_underscore(source: &str) -> bool {
    source.contains('_') && {
        let sf = SourceFile::new("check_underscore.bn", source);
        bn_frontend::lexer::lex(&sf).is_ok_and(|toks| {
            toks.iter().any(|t| {
                matches!(&t.kind, bn_frontend::token::TokenKind::Identifier(name) if name == "_")
            })
        })
    }
}

#[cfg(test)]
#[path = "interactive_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "interactive_session_tests.rs"]
mod session_tests;

/// The text of held turn output: what it kept, after the line that says
/// how many earlier bytes were dropped, if any (ide-tooling.md, "Interactive
/// sessions").
pub(crate) fn held_text(taken: TakenOutput) -> String {
    let mut text = taken.dropped_notice().unwrap_or_default();
    for (_, bytes) in taken.parts {
        text.push_str(&String::from_utf8_lossy(&bytes));
    }
    text
}
