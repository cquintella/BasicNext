// Basic Next interactive session symbol accumulator
// Accumulates module declarations and variables across REPL / interactive turns
// while compiling each submission into validated BN IR before execution (W1–W5).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use bn_diag::Diagnostic;
use bn_source::SourceFile;

use super::session_locator::{TurnLocator, indented};

use crate::{
    ast::Expression,
    frontend_session::FrontendSession,
    lexer::lex,
    module_graph::ModuleRoot,
    parser::parse_expression,
    prepare::{Prepared, prepare},
    session::trim_newlines,
    token::{Symbol, Token, TokenKind},
};

/// Mode of compilation of a single interactive turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmissionKind {
    Expression,
    Statement,
    Declaration,
    Import,
    Empty,
}

/// Artifact prepared by the session accumulator ready for interpretation.
#[derive(Debug)]
pub struct PreparedSubmission {
    pub kind: SubmissionKind,
    pub prepared: Prepared,
    pub result_expression: Option<Expression>,
    /// Maps a run-time diagnostic of `prepared` back to the turn.
    pub locator: Option<TurnLocator>,
}

/// The in-memory file a session program is synthesized as.
const SESSION_FILE: &str = "session.bn";

/// The name a session binds to the value of an expression turn.
pub const LAST_VALUE: &str = "_";

/// State of variable and symbol bindings across turns in an interactive session.
#[derive(Debug, Default)]
pub struct SessionAccumulator {
    frontend_session: FrontendSession,
    module_roots: Vec<ModuleRoot>,
    imports: Vec<String>,
    constants: Vec<String>,
    declarations: Vec<String>,
    variables: BTreeMap<String, String>,
    /// How a later turn declares a variable with vectors of computed
    /// dimensions; `variables` keeps the type as it is shown.
    evaluated_types: BTreeMap<String, String>,
    history: Vec<String>,
    turn: usize,
    /// The names the turn being compiled defines: their earlier definitions
    /// are left out of the synthesized program, so the newest one wins
    /// (ide-tooling.md, "Interactive sessions").
    redefined: BTreeSet<String>,
    /// The carried variables that are constants: a later turn cannot assign them.
    constant_variables: BTreeSet<String>,
    /// Whether the last compiled `CONST` turn was compiled as a local constant
    /// of the turn (its value reads the session) instead of a module constant.
    local_constant: bool,
    /// How the last compiled turn reads inside `Start`, for `export_program`:
    /// its statements, or an expression turn as the `PRINT` that shows it.
    last_entry_body: Option<String>,
    /// The `Start` body of every committed turn, in order.
    entry_lines: Vec<String>,
    /// The turn being compiled, as typed: diagnostics are reported in it.
    turn_text: String,
    /// The locator of the last program analyzed or prepared without error.
    last_locator: Option<TurnLocator>,
}

impl SessionAccumulator {
    /// Creates a fresh session accumulator with no prior declarations.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets explicit module search roots for resolving imported modules.
    pub fn set_module_roots(&mut self, roots: Vec<ModuleRoot>) {
        self.module_roots = roots;
    }

    /// Current turn sequence counter (starts at 0).
    #[must_use]
    pub fn turn_count(&self) -> usize {
        self.turn
    }

    /// Returns the live variable bindings in the session (name -> type).
    #[must_use]
    pub fn variables(&self) -> &BTreeMap<String, String> {
        &self.variables
    }

    /// Returns accumulated history of committed submissions.
    #[must_use]
    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Returns accumulated imports across session turns.
    #[must_use]
    pub fn imports(&self) -> &[String] {
        &self.imports
    }

    /// Returns accumulated constants across session turns.
    #[must_use]
    pub fn constants(&self) -> &[String] {
        &self.constants
    }

    /// Returns accumulated declarations across session turns.
    #[must_use]
    pub fn declarations(&self) -> &[String] {
        &self.declarations
    }

    /// Resets all accumulated variables, declarations, and history.
    pub fn reset(&mut self) {
        self.imports.clear();
        self.constants.clear();
        self.declarations.clear();
        self.variables.clear();
        self.evaluated_types.clear();
        self.constant_variables.clear();
        self.entry_lines.clear();
        self.last_entry_body = None;
        self.history.clear();
        self.turn = 0;
        self.frontend_session = FrontendSession::default();
    }

    /// Commits the successful result of an executed turn into session history and active bindings.
    pub fn commit_turn(&mut self, source: &str, new_variables: BTreeMap<String, String>) {
        let (top_kind, decl_name) = classify_top_level_source(source);
        let trimmed = source.trim();
        match top_kind {
            TopLevelKind::Import => {
                if !self.imports.iter().any(|i| i == trimmed) {
                    self.imports.push(trimmed.to_string());
                }
            }
            TopLevelKind::Constant if !self.local_constant => {
                if let Some(ref name) = decl_name {
                    self.constants
                        .retain(|c| extract_decl_name(c).as_ref() != Some(name));
                }
                self.constants.push(trimmed.to_string());
            }
            TopLevelKind::Declaration => {
                if let Some(ref name) = decl_name {
                    self.declarations
                        .retain(|d| extract_decl_name(d).as_ref() != Some(name));
                }
                self.declarations.push(trimmed.to_string());
            }
            _ => {}
        }
        for (name, ty) in new_variables {
            self.variables.insert(name, ty);
        }
        if let Some(body) = self.last_entry_body.take() {
            self.entry_lines.push(body);
        }
        self.history.push(source.to_string());
        self.turn += 1;
    }

    /// Records whether the carried variable `name` is a constant, so later
    /// turns cannot assign it.
    pub fn set_variable_constant(&mut self, name: &str, constant: bool) {
        if constant {
            self.constant_variables.insert(name.to_owned());
        } else {
            self.constant_variables.remove(name);
        }
    }

    /// Records how later turns declare `name`, whose turn evaluated the
    /// dimensions of its vectors; `None` for a type without computed ones.
    pub fn set_evaluated_type(&mut self, name: &str, declared: Option<String>) {
        match declared {
            Some(declared) => self.evaluated_types.insert(name.to_owned(), declared),
            None => self.evaluated_types.remove(name),
        };
    }

    /// Removes a variable from the accumulated session symbols.
    pub fn remove_variable(&mut self, name: &str) {
        self.variables.remove(name);
        self.evaluated_types.remove(name);
        self.constant_variables.remove(name);
    }

    /// Compiles a submission into a fully validated `Prepared` artifact, classifying its submission kind.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic if the submission fails parsing, semantic analysis, or IR validation.
    pub fn compile_submission(
        &mut self,
        submission_source: &str,
    ) -> Result<PreparedSubmission, Diagnostic> {
        let prepared = self.compile_turn(submission_source)?;
        let trimmed = submission_source.trim();
        self.last_entry_body = match prepared.kind {
            SubmissionKind::Statement => Some(indented(submission_source)),
            SubmissionKind::Expression => Some(format!("    PRINT ({trimmed})\n")),
            _ => None,
        };
        Ok(prepared)
    }

    #[allow(clippy::too_many_lines)]
    fn compile_turn(&mut self, submission_source: &str) -> Result<PreparedSubmission, Diagnostic> {
        let trimmed = submission_source.trim();
        let (top_kind, _) = classify_top_level_source(submission_source);
        self.redefined = defined_names(submission_source);
        submission_source.clone_into(&mut self.turn_text);

        if top_kind == TopLevelKind::Empty {
            let synthetic = self.synthesize_program("");
            return self.prepare_synthetic(synthetic, SubmissionKind::Empty, None);
        }

        if top_kind == TopLevelKind::Import {
            let synthetic = self.synthesize_program_with_decl(trimmed, "");
            return self.prepare_synthetic(synthetic, SubmissionKind::Import, None);
        }

        self.local_constant = false;
        if top_kind == TopLevelKind::Declaration {
            let synthetic = self.synthesize_program_with_decl(trimmed, "");
            return self.prepare_synthetic(synthetic, SubmissionKind::Declaration, None);
        }
        if top_kind == TopLevelKind::Constant {
            let synthetic = self.synthesize_program_with_decl(trimmed, "");
            let module_constant =
                self.prepare_synthetic(synthetic, SubmissionKind::Declaration, None);
            if module_constant.is_ok() {
                return module_constant;
            }
            // A constant whose value reads the session is a local constant of
            // the turn, as in a function body.
            let body = format!("    {trimmed}\n");
            let synthetic = self.synthesize_program(&body);
            return match self.prepare_synthetic(synthetic, SubmissionKind::Statement, None) {
                Ok(prepared) => {
                    self.local_constant = true;
                    Ok(prepared)
                }
                Err(_) => module_constant,
            };
        }

        // The semantic diagnostic of a turn read as an expression: reported
        // when the turn is not a valid statement either (ide-tooling.md,
        // "Interactive sessions"), instead of a syntax error from that reading.
        let mut probe_error = None;
        // Standalone expression check
        let source_file = SourceFile::new("repl_expr.bn", submission_source);
        if let Ok(tokens) = lex(&source_file) {
            let expr_tokens = trim_newlines(&tokens);
            if !is_assignment_statement(expr_tokens)
                && let Ok(expr) = parse_expression(expr_tokens)
                && !trimmed.starts_with("LET ")
                && !trimmed.starts_with("PRINT ")
                && !trimmed.starts_with("IF ")
                && !trimmed.starts_with("WHILE ")
                && !trimmed.starts_with("FOR ")
                && !trimmed.starts_with("REPEAT ")
                && !trimmed.starts_with("DELETE ")
                && !trimmed.starts_with("RELEASE ")
            {
                let uses_underscore = expr_tokens
                    .iter()
                    .any(|t| matches!(&t.kind, TokenKind::Identifier(name) if name == "_"));

                let probe_body = format!("    PRINT ({trimmed})\n");
                let synthetic_probe = self.synthesize_program(&probe_body);
                let expr_offset = synthetic_probe.rfind(trimmed).unwrap_or(0);
                // The probe is analyzed only, to learn the expression's type; the
                // program that runs is lowered once.
                match self.analyze_synthetic(synthetic_probe) {
                    Err(diagnostic) => probe_error = Some(diagnostic),
                    Ok(analyzed_probe) => {
                        let probe_locator = self.last_locator.clone();
                        let ty_str = analyzed_probe.root_model().and_then(|m| {
                            m.expressions
                                .iter()
                                .filter(|e| e.span.start().offset >= expr_offset)
                                .max_by_key(|e| {
                                    e.span.end().offset.saturating_sub(e.span.start().offset)
                                })
                                .map(|e| {
                                    crate::semantic::source_type_text(&e.ty, &analyzed_probe.graph)
                                })
                        });

                        if let Some(ty) = ty_str {
                            if ty == "VOID" {
                                let mut start_body = String::new();
                                for line in submission_source.lines() {
                                    start_body.push_str("    ");
                                    start_body.push_str(line);
                                    start_body.push('\n');
                                }
                                let synthetic = self.synthesize_program(&start_body);
                                return self.prepare_synthetic(
                                    synthetic,
                                    SubmissionKind::Statement,
                                    None,
                                );
                            }
                            let mut final_body = String::new();
                            if uses_underscore
                                && self.variables.get("_").map(String::as_str) == Some(&ty)
                            {
                                final_body.push_str("    _ = (");
                                final_body.push_str(trimmed);
                                final_body.push_str(")\n");
                            } else if !uses_underscore {
                                push_variable_decl(&mut final_body, LAST_VALUE, &ty);
                                final_body.pop();
                                final_body.push_str(" = (");
                                final_body.push_str(trimmed);
                                final_body.push_str(")\n");
                            } else {
                                final_body.push_str("    PRINT (");
                                final_body.push_str(trimmed);
                                final_body.push_str(")\n");
                            }

                            let synthetic_final = if uses_underscore {
                                self.synthesize_program(&final_body)
                            } else {
                                self.synthesize_program_excluding(Some("_"), "", &final_body)
                            };

                            self.frontend_session
                                .set_result((!uses_underscore).then_some(LAST_VALUE));
                            let prepared_final = self.prepare_synthetic(
                                synthetic_final,
                                SubmissionKind::Expression,
                                None,
                            );
                            self.frontend_session.set_result(None);
                            if let Ok(mut prepared_final) = prepared_final {
                                prepared_final.result_expression = Some(expr);
                                return Ok(prepared_final);
                            }
                        }
                        if let Ok(prepared) = crate::prepare::lower_analyzed(
                            analyzed_probe,
                            &mut self.frontend_session,
                        ) {
                            return Ok(PreparedSubmission {
                                kind: SubmissionKind::Expression,
                                prepared,
                                result_expression: Some(expr),
                                locator: probe_locator,
                            });
                        }
                    }
                }
            }
        }

        // Otherwise compile as a sequence of statements inside Start
        let mut start_body = String::new();
        for line in submission_source.lines() {
            start_body.push_str("    ");
            start_body.push_str(line);
            start_body.push('\n');
        }
        let synthetic = self.synthesize_program(&start_body);
        match (
            self.prepare_synthetic(synthetic, SubmissionKind::Statement, None),
            probe_error,
        ) {
            (Err(_), Some(diagnostic)) => Err(diagnostic),
            (result, _) => result,
        }
    }

    fn synthesize_program(&self, start_statements: &str) -> String {
        self.synthesize_program_excluding(None, "", start_statements)
    }

    fn synthesize_program_with_decl(&self, extra_decl: &str, start_statements: &str) -> String {
        self.synthesize_program_excluding(None, extra_decl, start_statements)
    }

    fn synthesize_program_excluding(
        &self,
        excluded: Option<&str>,
        extra_decl: &str,
        start_statements: &str,
    ) -> String {
        let mut buffer = String::new();
        for import in &self.imports {
            buffer.push_str(import);
            buffer.push('\n');
        }
        for constant in self.constants.iter().filter(|c| !self.is_redefined(c)) {
            buffer.push_str(constant);
            buffer.push('\n');
        }
        for decl in self.declarations.iter().filter(|d| !self.is_redefined(d)) {
            buffer.push_str(decl);
            buffer.push('\n');
        }
        if !extra_decl.is_empty() {
            buffer.push_str(extra_decl);
            buffer.push('\n');
        }
        push_start_header(&mut buffer);
        for (name, ty) in &self.variables {
            if Some(name.as_str()) != excluded && !self.redefined.contains(name) {
                let ty = self.evaluated_types.get(name).unwrap_or(ty);
                push_variable_decl(&mut buffer, name, ty);
            }
        }
        buffer.push_str(start_statements);
        push_end_function(&mut buffer);
        buffer
    }

    /// The names the last compiled turn defines again: a host drops their
    /// earlier values before it runs the turn.
    #[must_use]
    pub const fn redefined(&self) -> &BTreeSet<String> {
        &self.redefined
    }

    /// The `CLASS` declarations of earlier turns that the last compiled turn
    /// defines again, each with the classes whose objects are objects of it:
    /// itself and every class that extends it, directly or through another.
    /// The session refuses the turn while a carried value reaches an object
    /// of one of them (ide-tooling.md, "Interactive sessions").
    #[must_use]
    pub fn replaced_classes(&self) -> Vec<(String, Vec<String>)> {
        let classes: Vec<(String, Option<String>)> = self
            .declarations
            .iter()
            .filter_map(|declaration| declared_class(declaration))
            .collect();
        classes
            .iter()
            .filter(|(name, _)| self.redefined.contains(name))
            .map(|(name, _)| {
                let mut family = vec![name.clone()];
                let mut next = 0;
                while let Some(ancestor) = family.get(next).cloned() {
                    next += 1;
                    for (class, base) in &classes {
                        if base.as_deref() == Some(ancestor.as_str()) && !family.contains(class) {
                            family.push(class.clone());
                        }
                    }
                }
                (name.clone(), family)
            })
            .collect()
    }

    /// Whether a stored constant or declaration names something the current
    /// turn defines again.
    fn is_redefined(&self, source: &str) -> bool {
        extract_decl_name(source).is_some_and(|name| self.redefined.contains(&name))
    }

    /// The carried variables the synthesized program declares, for the
    /// frontend to treat as supplied bindings.
    fn carried_names(&self) -> BTreeSet<String> {
        self.variables
            .keys()
            .filter(|name| !self.redefined.contains(*name))
            .cloned()
            .collect()
    }

    /// Loads and analyzes a synthesized session program without lowering it.
    fn analyze_synthetic(
        &mut self,
        synthetic_source: String,
    ) -> Result<crate::prepare::Analyzed, Diagnostic> {
        self.frontend_session
            .set_carried(self.carried_names(), self.constant_variables.clone());
        let entry_path = PathBuf::from(SESSION_FILE);
        let mut overlays = BTreeMap::new();
        overlays.insert(entry_path.clone(), synthetic_source);
        let analyzed = crate::prepare::analyze_entry(
            &entry_path,
            &mut self.frontend_session,
            &overlays,
            &self.module_roots,
        );
        let locator = self.locator_of(&overlays[&entry_path]);
        let analyzed =
            analyzed.map_err(|error| located(error.into_diagnostic(), locator.as_ref()))?;
        self.last_locator = locator;
        Ok(analyzed)
    }

    fn prepare_synthetic(
        &mut self,
        synthetic_source: String,
        kind: SubmissionKind,
        result_expression: Option<Expression>,
    ) -> Result<PreparedSubmission, Diagnostic> {
        self.frontend_session
            .set_carried(self.carried_names(), self.constant_variables.clone());
        let entry_path = PathBuf::from(SESSION_FILE);
        let mut overlays = BTreeMap::new();
        overlays.insert(entry_path.clone(), synthetic_source);

        let prepared = prepare(
            &entry_path,
            &mut self.frontend_session,
            &overlays,
            &self.module_roots,
        );
        let locator = self.locator_of(&overlays[&entry_path]);
        let prepared =
            prepared.map_err(|error| located(error.into_diagnostic(), locator.as_ref()))?;
        self.last_locator.clone_from(&locator);

        Ok(PreparedSubmission {
            kind,
            prepared,
            result_expression,
            locator,
        })
    }

    /// The locator of `synthetic` once the frontend session holds it: the
    /// source its spans name.
    fn locator_of(&self, synthetic: &str) -> Option<TurnLocator> {
        let source = self.frontend_session.source_with_text(synthetic)?;
        TurnLocator::new(synthetic, &self.turn_text, source)
    }

    /// Reconstructs a full Basic Next source file representing the accumulated session.
    #[must_use]
    pub fn export_program(&self) -> String {
        let mut buffer = String::new();
        for import in &self.imports {
            buffer.push_str(import);
            buffer.push('\n');
        }
        if !self.imports.is_empty() {
            buffer.push('\n');
        }
        for constant in &self.constants {
            buffer.push_str(constant);
            buffer.push('\n');
        }
        for decl in &self.declarations {
            buffer.push_str(decl);
            buffer.push('\n');
            buffer.push('\n');
        }
        let has_user_start = self
            .declarations
            .iter()
            .any(|d| extract_decl_name(d).as_deref() == Some(bn_ir::names::ENTRY));
        if !has_user_start {
            push_export_start_header(&mut buffer);
            for body in &self.entry_lines {
                buffer.push_str(body);
            }
            push_end_function(&mut buffer);
        }
        buffer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TopLevelKind {
    Empty,
    Import,
    Constant,
    Declaration,
    Other,
}

fn classify_top_level_tokens(tokens: &[Token]) -> (TopLevelKind, Option<String>) {
    let meaningful: Vec<&Token> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Eof))
        .collect();

    if meaningful.is_empty() {
        return (TopLevelKind::Empty, None);
    }

    let mut idx = 0;
    if matches!(&meaningful[idx].kind, TokenKind::Keyword(w) if *w == "EXPORT") {
        idx += 1;
        if idx >= meaningful.len() {
            return (TopLevelKind::Other, None);
        }
    }

    match &meaningful[idx].kind {
        TokenKind::Keyword(w) if *w == "IMPORT" => (TopLevelKind::Import, None),
        TokenKind::Keyword(w) if *w == "CONST" => {
            let name = meaningful.get(idx + 1).and_then(|t| match &t.kind {
                TokenKind::Identifier(name) => Some(name.clone()),
                _ => None,
            });
            (TopLevelKind::Constant, name)
        }
        TokenKind::Keyword(w)
            if matches!(*w, "FUNCTION" | "CLASS" | "STRUCT" | "INTERFACE" | "ENUM") =>
        {
            let name = meaningful.get(idx + 1).and_then(|t| match &t.kind {
                TokenKind::Identifier(name) => Some(name.clone()),
                _ => None,
            });
            (TopLevelKind::Declaration, name)
        }
        _ => (TopLevelKind::Other, None),
    }
}

fn classify_top_level_source(source: &str) -> (TopLevelKind, Option<String>) {
    let source_file = SourceFile::new("top_level_probe.bn", source);
    if let Ok(tokens) = lex(&source_file) {
        classify_top_level_tokens(&tokens)
    } else {
        (TopLevelKind::Other, None)
    }
}

fn is_assignment_statement(tokens: &[Token]) -> bool {
    match tokens.first().map(|t| &t.kind) {
        Some(TokenKind::Identifier(_)) => {}
        Some(TokenKind::Keyword(kw)) if *kw != "LET" && *kw != "CONST" => {}
        _ => return false,
    }
    let mut depth = 0;
    for token in tokens {
        match &token.kind {
            TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket) => depth += 1,
            TokenKind::Symbol(Symbol::RightParen | Symbol::RightBracket) if depth > 0 => depth -= 1,
            TokenKind::Symbol(
                Symbol::Assign
                | Symbol::PlusAssign
                | Symbol::MinusAssign
                | Symbol::StarAssign
                | Symbol::SlashAssign
                | Symbol::PercentAssign
                | Symbol::PowerAssign,
            ) if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn push_start_header(buffer: &mut String) {
    buffer.push_str("FUNCTION");
    buffer.push(' ');
    buffer.push_str(bn_ir::names::SESSION_ENTRY);
    buffer.push_str("()");
    buffer.push_str(" AS");
    buffer.push_str(" VOID\n");
}

fn push_export_start_header(buffer: &mut String) {
    buffer.push_str("FUNCTION");
    buffer.push_str(" Start()");
    buffer.push_str(" AS");
    buffer.push_str(" VOID\n");
}

fn push_end_function(buffer: &mut String) {
    buffer.push_str("END");
    buffer.push_str(" FUNCTION\n");
}

fn push_variable_decl(buffer: &mut String, name: &str, ty: &str) {
    buffer.push_str("    LET ");
    buffer.push_str(name);
    buffer.push_str(" AS ");
    buffer.push_str(ty);
    buffer.push('\n');
}

/// The names a turn defines at its top level: a `CONST` or a declaration
/// (`FUNCTION`, `CLASS`, `STRUCT`, `INTERFACE`), or the names each `LET`
/// outside the turn's blocks binds. A turn that does not lex defines nothing.
fn defined_names(source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(name) = extract_decl_name(source.trim()) {
        names.insert(name);
        return names;
    }
    let Ok(tokens) = lex(&SourceFile::new(SESSION_FILE, source)) else {
        return names;
    };
    let keyword = |index: usize, word: &str| {
        tokens
            .get(index)
            .is_some_and(|token| matches!(&token.kind, TokenKind::Keyword(k) if *k == word))
    };
    let mut depth = 0_usize;
    let mut line_start = true;
    for (index, token) in tokens.iter().enumerate() {
        if matches!(token.kind, TokenKind::Newline) {
            line_start = true;
            continue;
        }
        if !line_start {
            continue;
        }
        line_start = false;
        if keyword(index, "END") {
            depth = depth.saturating_sub(1);
        } else if keyword(index, "WHILE") || keyword(index, "FOR") || keyword(index, "REPEAT") {
            depth += 1;
        } else if keyword(index, "IF") {
            // A block IF ends its line with THEN; a single-line IF does not.
            let rest = tokens[index..]
                .iter()
                .take_while(|token| !matches!(token.kind, TokenKind::Newline | TokenKind::Eof));
            if rest
                .last()
                .is_some_and(|token| matches!(&token.kind, TokenKind::Keyword(k) if *k == "THEN"))
            {
                depth += 1;
            }
        } else if keyword(index, "LET") && depth == 0 {
            names.extend(let_names(&tokens[index + 1..]));
        }
    }
    names
}

/// The names the `LET` before `tokens` declares: `a, b` before its type, or those
/// of `[a, b AS T]`, each with a type of its own.
fn let_names(tokens: &[Token]) -> Vec<String> {
    let mut names = Vec::new();
    let brackets = matches!(
        tokens.first().map(|token| &token.kind),
        Some(TokenKind::Symbol(Symbol::LeftBracket))
    );
    let mut depth = 0_usize;
    let mut name_next = true;
    for token in tokens {
        match &token.kind {
            TokenKind::Symbol(Symbol::LeftBracket) if brackets => depth += 1,
            TokenKind::Symbol(Symbol::RightBracket) if depth > 1 => depth -= 1,
            TokenKind::Symbol(Symbol::Comma) if !brackets || depth == 1 => name_next = true,
            TokenKind::Identifier(name) if name_next => {
                names.push(name.clone());
                name_next = false;
            }
            TokenKind::Newline | TokenKind::Eof | TokenKind::Symbol(Symbol::RightBracket) => break,
            _ if !brackets => break,
            _ => {}
        }
    }
    names
}

/// `diagnostic` with its spans in the turn, when `locator` knows the program.
fn located(mut diagnostic: Diagnostic, locator: Option<&TurnLocator>) -> Diagnostic {
    if let Some(locator) = locator {
        locator.locate(&mut diagnostic);
    }
    diagnostic
}

fn extract_decl_name(source: &str) -> Option<String> {
    let (kind, name) = classify_top_level_source(source);
    if matches!(kind, TopLevelKind::Declaration | TopLevelKind::Constant) {
        name
    } else {
        None
    }
}

/// The name a `CLASS` declaration declares and the class it extends, `None`
/// for any other source.
fn declared_class(source: &str) -> Option<(String, Option<String>)> {
    let tokens = lex(&SourceFile::new("class_probe.bn", source)).ok()?;
    let mut words = tokens
        .iter()
        .filter(|token| !matches!(token.kind, TokenKind::Newline | TokenKind::Eof))
        .skip_while(|token| matches!(&token.kind, TokenKind::Keyword(word) if *word == "EXPORT"));
    match (words.next().map(|t| &t.kind), words.next().map(|t| &t.kind)) {
        (Some(TokenKind::Keyword(word)), Some(TokenKind::Identifier(name))) if *word == "CLASS" => {
            let base = match (words.next().map(|t| &t.kind), words.next().map(|t| &t.kind)) {
                (Some(TokenKind::Keyword(word)), Some(TokenKind::Identifier(base)))
                    if *word == "EXTENDS" =>
                {
                    Some(base.clone())
                }
                _ => None,
            };
            Some((name.clone(), base))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "session_accumulator_tests.rs"]
mod tests;
