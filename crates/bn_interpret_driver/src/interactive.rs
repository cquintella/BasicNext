// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared interactive turn execution coordinator.
//!
//! Coordinates compilation, execution, variable tracking, and turn commitment
//! for multi-turn interactive environments (such as the Jupyter session server
//! in `bni` and the interactive terminal REPL in `bnr`).

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufReader, Read, Write};

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_frontend::{SessionAccumulator, SubmissionKind};
use bn_interp::session::InteractiveSession;
use bn_ir::SymbolId;
use bn_source::{Position, Revision, SourceFile, SourceId, Span};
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
            copy: Vec::new(),
            output: &mut output,
        };
        let exec_res = session.execute_submission(
            &prepared_sub.prepared.validated,
            &var_symbol_map,
            &mut BufReader::new(input),
            &mut tee,
        );
        let stdout = String::from_utf8_lossy(&tee.copy).into_owned();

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

/// Writes through to `output`, flushing each write, and keeps a copy.
struct Tee<'a, W: Write> {
    copy: Vec<u8>,
    output: &'a mut W,
}

impl<W: Write> Write for Tee<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.write_all(bytes)?;
        self.output.flush()?;
        self.copy.extend_from_slice(bytes);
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
) -> BTreeMap<String, String> {
    let mut types = BTreeMap::new();
    let Some(model) = prepared.root_model() else {
        return types;
    };
    let top_level = top_level_bindings(prepared.root_program());
    for name in updated.keys() {
        // A loop counter or a block's binding is not a session binding.
        if !top_level.contains(name.as_str()) {
            session.forget_variable(name);
            continue;
        }
        if let Some(sym) = model.symbols.iter().rev().find(|s| &s.name == name) {
            accumulator.set_variable_constant(name, sym.constant);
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
        ],
        vec![Label {
            span: Span {
                start: position,
                end: position,
            },
            style: LabelStyle::Primary,
            text: None,
        }],
    );
    // The schema (`name`, `context`) and the primary label are fixed here.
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
mod tests {
    use super::*;
    use bn_interp::HostEnv;

    fn test_environment() -> (SessionAccumulator, InteractiveSession) {
        let host = HostEnv::sandbox(Vec::new());
        let session = InteractiveSession::new(host);
        let accumulator = SessionAccumulator::new();
        (accumulator, session)
    }

    #[test]
    fn coordinator_expression_turn_success() {
        let (mut accumulator, mut session) = test_environment();

        // Turn 1: variable declaration
        let out1 = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "LET x AS INTEGER = 10",
        );
        match out1 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.exit_code, 0);
                assert_eq!(res.submission_kind, SubmissionKind::Statement);
                assert_eq!(res.result_type, None);
            }
            other => panic!("expected success, got {other:?}"),
        }

        // Turn 2: expression using variable
        let out2 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "x + 5");
        match out2 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.exit_code, 0);
                assert_eq!(res.submission_kind, SubmissionKind::Expression);
                assert_eq!(res.result_value.as_deref(), Some("15"));
                assert_eq!(res.result_type.as_deref(), Some("INT32"));
            }
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[test]
    fn coordinator_compilation_failure_leaves_accumulator_intact() {
        let (mut accumulator, mut session) = test_environment();

        let out1 = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "LET val AS INTEGER = 42",
        );
        assert!(matches!(out1, TurnOutcome::Success(_)));

        // Invalid turn: syntax error
        let out2 = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "LET broken AS INTEGER =",
        );
        assert!(matches!(out2, TurnOutcome::CompilationFailure(_)));

        // Subsequent turn can still read prior valid variable
        let out3 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val * 2");
        match out3 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.result_value.as_deref(), Some("84"));
            }
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[test]
    fn coordinator_runtime_failure_is_reported() {
        let (mut accumulator, mut session) = test_environment();

        let out = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "10 DIV 0");
        match out {
            TurnOutcome::RuntimeFailure { diagnostic, .. } => {
                assert_eq!(diagnostic.code, "DIVISION_BY_ZERO");
            }
            other => panic!("expected runtime failure, got {other:?}"),
        }
    }

    #[test]
    fn coordinator_captures_stdout_from_print() {
        let (mut accumulator, mut session) = test_environment();

        let out = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "PRINT \"hello coordinator\"",
        );
        match out {
            TurnOutcome::Success(res) => {
                assert_eq!(res.stdout.trim(), "hello coordinator");
                assert_eq!(res.submission_kind, SubmissionKind::Statement);
            }
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[test]
    fn coordinator_expression_resets_underscore_unless_referenced() {
        let (mut accumulator, mut session) = test_environment();

        // Turn 1: 10 + 20 -> _ = 30
        let out1 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "10 + 20");
        match out1 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.result_value.as_deref(), Some("30"));
            }
            other => panic!("expected success, got {other:?}"),
        }

        // Turn 2: references _ -> _ + 5 = 35
        let out2 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "_ + 5");
        match out2 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.result_value.as_deref(), Some("35"));
            }
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[test]
    fn coordinator_reassignment_and_new_bindings() {
        let (mut accumulator, mut session) = test_environment();

        let out1 = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "LET val AS INT32 = 42",
        );
        assert!(matches!(out1, TurnOutcome::Success(_)));
        assert_eq!(
            accumulator.variables().get("val"),
            Some(&"INT32".to_string())
        );

        // Reassign existing variable
        let out2 =
            InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val = 100");
        assert!(matches!(out2, TurnOutcome::Success(_)));

        // Read updated variable
        let out3 = InteractiveCoordinator::execute_turn(&mut accumulator, &mut session, "val + 1");
        match out3 {
            TurnOutcome::Success(res) => {
                assert_eq!(res.result_value.as_deref(), Some("101"));
            }
            other => panic!("expected success, got {other:?}"),
        }

        // Introduce second variable
        let out4 = InteractiveCoordinator::execute_turn(
            &mut accumulator,
            &mut session,
            "LET greeting AS STRING = \"hello\"",
        );
        assert!(matches!(out4, TurnOutcome::Success(_)));
        assert_eq!(
            accumulator.variables().get("greeting"),
            Some(&"STRING".to_string())
        );
        assert!(accumulator.variables().contains_key("val"));
        assert!(accumulator.variables().contains_key("greeting"));
        assert!(accumulator.variables().contains_key("_"));
    }
}

#[cfg(test)]
#[path = "interactive_session_tests.rs"]
mod session_tests;
