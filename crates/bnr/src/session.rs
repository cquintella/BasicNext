// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interactive session engine adapter for `bnr`.

use std::{
    collections::HashMap,
    fmt::Write as _,
    io,
    sync::{Arc, atomic::AtomicBool},
};

use bn_cli::{diagnostics::present_diagnostic, options::Options};
use bn_frontend::{
    SessionAccumulator, SubmissionCompleteness, SubmissionKind, ast::Item, classify_submission,
    lexer::lex, parser::parse, token::reserved_words,
};
use bn_interp::{ArcInspection, InteractiveSession};
use bn_interpret_driver::{
    environment::host_env,
    interactive::{InteractiveCoordinator, OUTPUT_TAIL_BYTES, TurnOutcome},
    options::InterpreterOptions,
};
use bn_ir::SymbolId;
use bn_source::SourceFile;

const PREVIEW_ROWS: usize = 5;

#[derive(Clone, Debug)]
pub struct BenchStats {
    pub iterations: usize,
    pub min_us: u128,
    pub median_us: u128,
    pub mean_us: u128,
    pub alloc_delta: usize,
}

#[derive(Clone, Debug)]
pub enum ExecutionOutcome {
    Success {
        stdout: String,
        result_value: Option<String>,
        result_type: Option<String>,
        structured_preview: Option<String>,
        /// One line per carried variable the turn released.
        notices: Vec<String>,
    },
    Failure {
        stdout: String,
        diagnostic: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct BindingInfo {
    pub name: String,
    pub type_name: String,
    pub status: String,
}

#[derive(Debug)]
pub struct ReplSession {
    accumulator: SessionAccumulator,
    session: InteractiveSession,
    cancel_token: Arc<AtomicBool>,
    /// Turns read INPUT from the terminal and write their output as it comes.
    live: bool,
    /// Restore live stdout TTY cursor/SGR on session teardown or reset.
    restore_console_stdout: bool,
}

impl ReplSession {
    /// Creates a new interactive REPL session from options.
    ///
    /// # Errors
    ///
    /// Returns configuration error string if host environment fails to initialize.
    pub fn new(options: &Options, interpreter: &InterpreterOptions) -> Result<Self, String> {
        Self::with_console_restore(options, interpreter, false)
    }

    /// Creates a REPL session that restores live TTY console state on exit when
    /// `restore_console_stdout` is true.
    ///
    /// # Errors
    ///
    /// Returns configuration error string if host environment fails to initialize.
    pub fn with_console_restore(
        options: &Options,
        interpreter: &InterpreterOptions,
        restore_console_stdout: bool,
    ) -> Result<Self, String> {
        let mut host = host_env(options, interpreter, Vec::new())?;
        if restore_console_stdout {
            host = bn_interpret_driver::environment::HostEnvDefaults::with_live_stdout_hosts(host);
        }
        let session = InteractiveSession::new(host);
        let cancel_token = session.cancel_flag();
        let mut accumulator = SessionAccumulator::new();
        accumulator.set_module_roots(options.module_paths.clone());
        Ok(Self {
            accumulator,
            session,
            cancel_token,
            live: false,
            restore_console_stdout,
        })
    }

    /// Connects turns to the terminal: INPUT reads standard input and the
    /// program's output is written to standard output as it is produced,
    /// so the caller must not print a turn's `stdout` again.
    pub const fn set_live(&mut self, live: bool) {
        self.live = live;
    }

    /// Whether turns are connected to the terminal (see [`Self::set_live`]).
    #[must_use]
    pub const fn is_live(&self) -> bool {
        self.live
    }

    #[must_use]
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_token)
    }

    #[must_use]
    pub fn classify(&self, source: &str) -> SubmissionCompleteness {
        classify_submission(source)
    }

    #[must_use]
    pub fn arc_inspection(&self) -> ArcInspection {
        self.session.arc_inspection()
    }

    #[must_use]
    pub fn export_program(&self) -> String {
        self.accumulator.export_program()
    }

    pub fn execute(&mut self, source: &str, options: &Options) -> ExecutionOutcome {
        if self.live {
            self.execute_from(source, options, Some((io::stdin().lock(), io::stdout())))
        } else {
            self.execute_from::<io::Empty, io::Sink>(source, options, None)
        }
    }

    /// Runs one turn. With `terminal`, INPUT reads its reader and the output
    /// is also written to its writer as it comes; without it, INPUT gets EOF.
    pub(crate) fn execute_from<R: io::Read, W: io::Write>(
        &mut self,
        source: &str,
        options: &Options,
        terminal: Option<(R, W)>,
    ) -> ExecutionOutcome {
        // An interrupt that came while no turn ran does not cancel this one.
        self.cancel_token
            .store(false, std::sync::atomic::Ordering::Release);
        let source_file = SourceFile::new("<session>", source);
        self.session
            .show_run_diagnostics(bn_interpret_driver::run::run_diagnostics(
                source_file.clone(),
                None,
                options.clone(),
            ));
        let outcome = match terminal {
            Some((input, output)) => InteractiveCoordinator::execute_turn_with_io(
                &mut self.accumulator,
                &mut self.session,
                source,
                input,
                output,
            ),
            None => InteractiveCoordinator::execute_turn(
                &mut self.accumulator,
                &mut self.session,
                source,
            ),
        };

        match outcome {
            TurnOutcome::CompilationFailure(diag) => {
                let formatted = present_diagnostic(&diag, &source_file, None, options);
                ExecutionOutcome::Failure {
                    stdout: String::new(),
                    diagnostic: Some(formatted),
                }
            }
            TurnOutcome::RuntimeFailure { stdout, diagnostic } => {
                let formatted = present_diagnostic(&diagnostic, &source_file, None, options);
                ExecutionOutcome::Failure {
                    stdout,
                    diagnostic: Some(formatted),
                }
            }
            TurnOutcome::Success(res) => {
                let mut structured_preview = None;
                if res.submission_kind == SubmissionKind::Expression
                    && let Some(ty) = res.result_type.as_deref()
                    && let Some(val) = res.updated_variables.get("_")
                {
                    if matches!(
                        val,
                        bn_value::Value::Object { .. } | bn_value::Value::LibraryHandle { .. }
                    ) {
                        structured_preview = self.preview_library_value();
                    }
                    if structured_preview.is_none() {
                        structured_preview = crate::format::format_structured_value(val, ty);
                    }
                }

                ExecutionOutcome::Success {
                    stdout: res.stdout,
                    result_value: res.result_value,
                    result_type: res.result_type,
                    structured_preview,
                    notices: res
                        .released
                        .iter()
                        .map(|name| bn_catalog::fill("cli", "session.released", &[("name", name)]))
                        .collect(),
                }
            }
        }
    }

    /// Runs a catalog preview query as a block of the session (it reads `_`)
    /// and returns what it printed. Its own bindings are block locals: they
    /// are forgotten, never carried.
    fn run_preview(&mut self, query: &str) -> Option<String> {
        let sub = self.accumulator.compile_submission(query).ok()?;
        let mut var_symbol_map = HashMap::new();
        if let Some(model) = sub.prepared.root_model() {
            for sym in &model.symbols {
                var_symbol_map.insert(sym.name.clone(), SymbolId::from_raw(sym.id.value()));
            }
        }
        let mut bytes = vec![0; OUTPUT_TAIL_BYTES];
        let mut stdout = io::Cursor::new(bytes.as_mut_slice());
        let execution = self.session.execute_submission(
            &sub.prepared.validated,
            &var_symbol_map,
            &mut io::BufReader::new(io::empty()),
            &mut stdout,
        );
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each name is forgotten on its own: the order changes nothing"
        )]
        for name in var_symbol_map.keys() {
            if !self.accumulator.variables().contains_key(name) {
                self.session.forget_variable(name);
            }
        }
        execution.ok()?;
        let written = usize::try_from(stdout.position()).ok()?;
        bytes.truncate(written);
        String::from_utf8(bytes).ok()
    }

    fn preview_library_value(&mut self) -> Option<String> {
        let ty = self.accumulator.variables().get("_")?;
        let source_type = ty
            .split(" OR ")
            .find(|part| part.ends_with(".Json") || part.ends_with(".DataFrame"))?;
        let (wanted_alias, class) = source_type.rsplit_once('.')?;
        let module = self.accumulator.imports().iter().find_map(|source| {
            let tokens = lex(&SourceFile::new("<session-preview-import>", source)).ok()?;
            let program = parse(&tokens).ok()?;
            match program.items.as_slice() {
                [Item::Import { path, alias, .. }] if alias == wanted_alias => {
                    let [module] = path.as_slice() else {
                        return None;
                    };
                    Some(module.clone())
                }
                _ => None,
            }
        })?;
        let bindings = self.accumulator.variables();
        let local = (0..=bindings.len())
            .map(|index| format!("bnrPreview{index}_"))
            .find(|prefix| {
                !bindings
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|(name, _)| name.starts_with(prefix))
            })?;
        let qualified = format!("{module}.{class}");
        match qualified.as_str() {
            kind if kind == bn_catalog::text("cli", "bnr.preview.json_type") => {
                let query = bn_catalog::fill(
                    "cli",
                    "bnr.query.json_stringify",
                    &[("alias", &wanted_alias), ("local", &local)],
                );
                let raw = self.run_preview(&query)?;
                crate::format::format_pretty_json(raw.trim())
            }
            kind if kind == bn_catalog::text("cli", "bnr.preview.frame_type") => {
                let rows = PREVIEW_ROWS.to_string();
                let query = bn_catalog::fill(
                    "cli",
                    "bnr.query.dataframe_preview",
                    &[("alias", &wanted_alias), ("rows", &rows), ("local", &local)],
                );
                let output = self.run_preview(&query)?;
                Self::preview_dataframe(&output)
            }
            _ => None,
        }
    }

    fn preview_dataframe(mut output: &str) -> Option<String> {
        let row_count: usize = preview_line(&mut output)?.parse().ok()?;
        let col_count: usize = preview_line(&mut output)?.parse().ok()?;
        let mut col_names = Vec::new();
        let mut col_types = Vec::new();
        let mut rows = vec![Vec::new(); row_count.min(PREVIEW_ROWS)];
        for _ in 0..col_count {
            col_names.push(preview_field(&mut output)?);
            col_types.push(preview_line(&mut output)?.to_owned());
            for row in &mut rows {
                row.push(preview_field(&mut output)?);
            }
        }
        output.is_empty().then(|| {
            crate::format::format_dataframe_table(
                &col_names, &col_types, &rows, row_count, col_count,
            )
        })
    }

    /// Resolves static type of an expression in the current session context.
    ///
    /// # Errors
    ///
    /// Returns formatted diagnostic if expression is invalid.
    pub fn type_of(&mut self, expr: &str, options: &Options) -> Result<String, String> {
        let prepared_sub = self.accumulator.compile_submission(expr).map_err(|diag| {
            let source_file = SourceFile::new("<session-type>", expr);
            present_diagnostic(&diag, &source_file, None, options)
        })?;
        if prepared_sub.kind == SubmissionKind::Expression {
            let ty_name = prepared_sub
                .prepared
                .models
                .first()
                .and_then(|m| {
                    m.expressions
                        .last()
                        .map(|e| bn_frontend::semantic::display(&e.ty))
                })
                .unwrap_or_else(|| "VOID".to_string());
            return Ok(ty_name);
        }
        Ok("VOID".to_string())
    }

    /// Returns list of active variables and their types.
    #[must_use]
    pub fn bindings(&self) -> Vec<BindingInfo> {
        // The session drops a binding when its value is released (redefined,
        // RELEASEd, or its type replaced), so every binding it lists is alive.
        self.accumulator
            .variables()
            .iter()
            .map(|(name, ty)| {
                let status = "ALIVE";
                BindingInfo {
                    name: name.clone(),
                    type_name: ty.clone(),
                    status: status.to_string(),
                }
            })
            .collect()
    }

    /// Resets all variables, declarations, and runtime state.
    ///
    /// # Errors
    ///
    /// Returns configuration error string if host re-initialization fails.
    pub fn reset(
        &mut self,
        options: &Options,
        interpreter: &InterpreterOptions,
    ) -> Result<(), String> {
        self.accumulator.reset();
        let mut host = host_env(options, interpreter, Vec::new())?;
        if self.restore_console_stdout {
            host = bn_interpret_driver::environment::HostEnvDefaults::with_live_stdout_hosts(host);
        }
        self.session = InteractiveSession::new(host);
        self.cancel_token = self.session.cancel_flag();
        Ok(())
    }

    /// Generates validated BN IR for a submission or the entire active session.
    pub fn ir_of(&mut self, target: &str) -> String {
        let source = if target.trim().is_empty() {
            self.accumulator.export_program()
        } else {
            target.to_string()
        };
        match self.accumulator.compile_submission(&source) {
            Ok(sub) => format!("{:?}", sub.prepared.validated),
            Err(_) => String::new(),
        }
    }

    /// Generates control flow graph summary for a submission or the active session.
    pub fn cfg_of(&mut self, target: &str) -> String {
        let source = if target.trim().is_empty() {
            self.accumulator.export_program()
        } else {
            target.to_string()
        };
        let mut output = String::new();
        if let Ok(sub) = self.accumulator.compile_submission(&source) {
            let module = sub.prepared.validated.as_module();
            if let Some(entry) = module.entry() {
                for block in &entry.blocks {
                    let _ = writeln!(output, "  block #{}:", block.id.0);
                    for instr in &block.instructions {
                        let _ = writeln!(output, "    {instr:?}");
                    }
                    let _ = writeln!(output, "    -> {:?}", block.terminator);
                }
            }
        }
        output
    }

    /// Micro-benchmarks an expression and measures execution times and ARC delta.
    ///
    /// # Errors
    ///
    /// Returns formatted diagnostic if compilation fails.
    pub fn bench(
        &mut self,
        expr: &str,
        iterations: usize,
        options: &Options,
    ) -> Result<BenchStats, String> {
        let prepared_sub = self.accumulator.compile_submission(expr).map_err(|diag| {
            let source_file = SourceFile::new("<session-bench>", expr);
            present_diagnostic(&diag, &source_file, None, options)
        })?;

        let mut var_symbol_map = HashMap::new();
        if let Some(model) = prepared_sub.prepared.root_model() {
            for sym in &model.symbols {
                var_symbol_map.insert(sym.name.clone(), SymbolId::from_raw(sym.id.value()));
            }
        }

        let initial_arc = self.session.arc_inspection();
        let mut times = Vec::with_capacity(iterations);

        for _ in 0..iterations {
            let input = io::empty();
            let mut output = io::sink();
            let start = std::time::Instant::now();
            let _ = self.session.execute_submission(
                &prepared_sub.prepared.validated,
                &var_symbol_map,
                &mut io::BufReader::new(input),
                &mut output,
            );
            times.push(start.elapsed());
        }

        let final_arc = self.session.arc_inspection();
        let summary = bn_interpret_driver::summarize_durations(&mut times);
        let alloc_delta = final_arc
            .live_memory_allocations
            .saturating_sub(initial_arc.live_memory_allocations);

        Ok(BenchStats {
            iterations,
            min_us: summary.min.as_micros(),
            median_us: summary.median.as_micros(),
            mean_us: summary.mean.as_micros(),
            alloc_delta,
        })
    }

    /// Returns completion candidates for a given prefix.
    #[must_use]
    pub fn complete_candidates(&self, prefix: &str, options: &Options) -> Vec<String> {
        let mut candidates = Vec::new();
        for kw in reserved_words() {
            if kw.starts_with(prefix) {
                candidates.push(kw.to_string());
            }
        }
        for name in self.accumulator.variables().keys() {
            if name.starts_with(prefix) {
                candidates.push(name.clone());
            }
        }
        for root in &options.module_paths {
            if let Ok(entries) = std::fs::read_dir(&root.path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("bn")
                        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                        && stem.starts_with(prefix)
                    {
                        candidates.push(stem.to_string());
                    }
                }
            }
        }
        candidates
    }

    /// Queries member documentation for a symbol or module.
    #[must_use]
    pub fn doc_symbol(&self, symbol: &str, options: &Options) -> Vec<String> {
        let mut methods = bn_frontend::host_member_names(symbol);
        if methods.is_empty() {
            let module_filename = format!("{symbol}.bn");
            // The roots an IMPORT in this session resolves against, BN_HOME and
            // the --module-path roots included.
            let entry = std::env::current_dir()
                .unwrap_or_default()
                .join(&module_filename);
            let roots = bn_frontend::module_graph::import_roots(
                &entry,
                bn_frontend::module_graph::configured_bn_home(),
                &options.module_paths,
            );
            for root in &roots {
                let path = root.path.join(&module_filename);
                if path.is_file() {
                    if let Ok(Some(content)) = bn_frontend::module_graph::read_source_text(&path) {
                        for line in content.lines() {
                            let trimmed = line.trim();
                            if trimmed.starts_with("EXPORT ") || trimmed.starts_with("PUBLIC ") {
                                methods.push(trimmed.to_string());
                            }
                        }
                    }
                    break;
                }
            }
        }
        methods
    }
}

fn preview_line<'a>(output: &mut &'a str) -> Option<&'a str> {
    let (line, rest) = output.split_once('\n')?;
    *output = rest;
    Some(line)
}

/// Text is byte-framed because a name or cell can contain a newline. The
/// negative length marks a scalar already rendered on one line by `PRINT`.
fn preview_field(output: &mut &str) -> Option<String> {
    let length = preview_line(output)?;
    let text = if length == "-1" {
        preview_line(output)?
    } else {
        let (text, rest) = output.split_at_checked(length.parse().ok()?)?;
        *output = rest.strip_prefix('\n')?;
        text
    };
    let mut cell = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            cell.extend(ch.escape_debug());
        } else {
            cell.push(ch);
        }
    }
    Some(cell)
}

#[cfg(test)]
#[path = "session_tests.rs"]
pub(crate) mod tests;
