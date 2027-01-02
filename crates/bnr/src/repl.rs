// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interactive Read-Eval-Print Loop terminal controller with autocomplete and history.

use std::{
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    sync::{Arc, Mutex},
};

use bn_cli::{
    diagnostics::present_diagnostic, help::option_error, options::Options, output::tool_error,
};
use bn_frontend::{SubmissionCompleteness, token::reserved_words};
use bn_interpret_driver::options::InterpreterOptions;
use bn_limits::source::SOURCE_BYTES;
use bn_source::SourceFile;
use rustyline::{
    Helper,
    completion::{Completer, Pair},
    error::ReadlineError,
    highlight::Highlighter,
    hint::Hinter,
    validate::Validator,
};

use crate::{
    commands::{CommandAction, handle_meta_command, handle_meta_command_to, is_meta_command},
    history::BnrHistory,
    session::{ExecutionOutcome, ReplSession},
};

pub const PROMPT_READY: &str = "bnr> ";
pub const PROMPT_COLLECTING: &str = "...> ";

struct ReplHelper {
    commands: Vec<String>,
    keywords: Vec<String>,
    context: Arc<Mutex<String>>,
    workspace_root: Option<PathBuf>,
}

impl Completer for ReplHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let safe_pos = if line.is_char_boundary(pos) {
            pos
        } else {
            line.char_indices()
                .map(|(i, _)| i)
                .take_while(|&i| i <= pos)
                .last()
                .unwrap_or(0)
        };
        let prefix = &line[..safe_pos];
        let word_start = prefix
            .char_indices()
            .rfind(|(_, c)| !c.is_alphanumeric() && *c != '_' && *c != ':' && *c != '.')
            .map_or(0, |(i, c)| i + c.len_utf8());
        let word = &prefix[word_start..];
        let mut matches = Vec::new();

        if word.starts_with(':') {
            for cmd in &self.commands {
                if cmd.starts_with(word) {
                    matches.push(Pair {
                        display: cmd.clone(),
                        replacement: cmd.clone(),
                    });
                }
            }
            return Ok((word_start, matches));
        }

        let ctx = self
            .context
            .lock()
            .map_or_else(|e| e.into_inner().clone(), |g| g.clone());
        let (repl_start, items) = bn_lsp::completion::complete_interactive(
            line,
            safe_pos,
            Some(&ctx),
            self.workspace_root.as_deref(),
        );

        if !items.is_empty() {
            for item in items {
                matches.push(Pair {
                    display: item.clone(),
                    replacement: item,
                });
            }
            return Ok((repl_start, matches));
        }

        if !word.is_empty() {
            for kw in &self.keywords {
                if kw.starts_with(word) {
                    matches.push(Pair {
                        display: kw.clone(),
                        replacement: kw.clone(),
                    });
                }
            }
        }

        Ok((word_start, matches))
    }
}

impl Hinter for ReplHelper {
    type Hint = String;
}

impl Highlighter for ReplHelper {}
impl Validator for ReplHelper {}
impl Helper for ReplHelper {}

fn resolve_history_path() -> Option<PathBuf> {
    let env_key = bn_catalog::text("cli", "msg.bnr_history_file");
    if let Some(path) = std::env::var_os(env_key) {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".bn_history"))
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn run_repl(options: &Options, interpreter: &InterpreterOptions, version: &str) -> ExitCode {
    let interactive_tty = io::stdin().is_terminal();
    let mut session = match ReplSession::with_console_restore(options, interpreter, interactive_tty)
    {
        Ok(s) => s,
        Err(err) => {
            let help = bn_catalog::fill(
                "cli",
                "help.bnr",
                &[
                    ("version", &version),
                    ("common_options", &bn_cli::help::COMMON_OPTIONS),
                    ("book_url", &bn_cli::help::BOOK_URL),
                ],
            );
            return option_error(&err, &help);
        }
    };

    if !options.path.is_empty() && options.path != "." {
        match fs::read_to_string(&options.path) {
            Ok(content) => match session.execute(&content, options) {
                ExecutionOutcome::Success { stdout, .. } => {
                    if !stdout.is_empty() {
                        bn_cli::output::write_output(&stdout);
                    }
                }
                ExecutionOutcome::Failure { stdout, diagnostic } => {
                    if !stdout.is_empty() {
                        bn_cli::output::write_output(&stdout);
                    }
                    if let Some(diag) = diagnostic {
                        bn_cli::error_line!("{diag}");
                    }
                    return tool_error();
                }
            },
            Err(err) => {
                bn_cli::error_line!("{err}");
                return tool_error();
            }
        }
    }

    if !io::stdin().is_terminal() {
        return run_non_interactive(&mut session, options);
    }
    session.set_live(true);
    // Ctrl-C while a turn runs cancels that turn; the session goes on.
    bn_os_process::cancel_on_interrupt(session.cancel_token());

    let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    bn_cli::output_line!(
        "{}",
        bn_catalog::fill(
            "cli",
            "msg.bnr_banner",
            &[("version", &version), ("target", &target)]
        )
    );

    let config = rustyline::Config::default();
    let history = BnrHistory::with_config(config);
    let mut rl = match rustyline::Editor::with_history(config, history) {
        Ok(editor) => editor,
        Err(err) => {
            bn_cli::error_line!("{err}");
            return tool_error();
        }
    };

    let mut helper_keywords: Vec<String> =
        reserved_words().iter().map(ToString::to_string).collect();
    let modules_text = bn_catalog::text("cli", "msg.bnr_autocomplete_modules");
    for m in modules_text.split(',') {
        helper_keywords.push(m.to_string());
    }

    let repl_context = Arc::new(Mutex::new(session.export_program()));
    let workspace_root = options.module_paths.first().map(|m| m.path.clone());
    let helper = ReplHelper {
        commands: vec![
            ":help".to_string(),
            ":quit".to_string(),
            ":q".to_string(),
            ":reset".to_string(),
            ":bindings".to_string(),
            ":vars".to_string(),
            ":type".to_string(),
            ":policy".to_string(),
            ":load".to_string(),
            ":clear".to_string(),
            ":arc".to_string(),
            ":ir".to_string(),
            ":cfg".to_string(),
            ":bench".to_string(),
            ":doc".to_string(),
            ":export".to_string(),
        ],
        keywords: helper_keywords,
        context: Arc::clone(&repl_context),
        workspace_root,
    };
    rl.set_helper(Some(helper));

    let update_context = |ctx: &Arc<Mutex<String>>, s: &ReplSession| {
        if let Ok(mut lock) = ctx.lock() {
            *lock = s.export_program();
        }
    };

    let history_file = resolve_history_path();
    if let Some(ref path) = history_file {
        let _ = rl.load_history(path);
    }

    let mut buffer = String::new();
    let status = loop {
        let prompt = if buffer.is_empty() {
            PROMPT_READY
        } else {
            PROMPT_COLLECTING
        };

        match rl.readline(prompt) {
            Ok(line) => {
                if !repl_line_fits(&buffer, &line) {
                    bn_cli::error_line!("{}", source_limit_error());
                    buffer.clear();
                    continue;
                }
                if buffer.is_empty() && is_meta_command(&line) {
                    match handle_meta_command(&line, &mut session, options, interpreter) {
                        CommandAction::Quit => {
                            let _ = rl.add_history_entry(&line);
                            break ExitCode::SUCCESS;
                        }
                        CommandAction::Continue => {
                            let _ = rl.add_history_entry(&line);
                            update_context(&repl_context, &session);
                            continue;
                        }
                        CommandAction::Failure => {
                            rl.history_mut().record_failure(&line);
                            continue;
                        }
                    }
                }

                if buffer.is_empty() && line.trim().is_empty() {
                    continue;
                }

                buffer.push_str(&line);
                buffer.push('\n');

                match session.classify(&buffer) {
                    SubmissionCompleteness::Incomplete { .. } => {}
                    SubmissionCompleteness::Invalid { diagnostic, .. } => {
                        let source_file = SourceFile::new("<session-classify>", &buffer);
                        let formatted =
                            present_diagnostic(&diagnostic, &source_file, None, options);
                        bn_cli::error_line!("{formatted}");
                        rl.history_mut().record_failure(buffer.trim_end());
                        buffer.clear();
                    }
                    SubmissionCompleteness::Complete { .. } => {
                        let submission = buffer.trim_end().to_string();
                        match session.execute(&buffer, options) {
                            ExecutionOutcome::Success {
                                stdout,
                                result_value,
                                result_type,
                                structured_preview,
                                notices,
                            } => {
                                for notice in &notices {
                                    bn_cli::error_line!("{notice}");
                                }
                                let _ = rl.add_history_entry(&submission);
                                update_context(&repl_context, &session);
                                // A preview replaces the value only, never
                                // what the turn printed.
                                if !stdout.is_empty() && !session.is_live() {
                                    bn_cli::output::write_output(&stdout);
                                }
                                if let Some(preview) = structured_preview {
                                    if let Some(ty) = result_type {
                                        bn_cli::output_line!("{preview} : {ty}");
                                    } else {
                                        bn_cli::output_line!("{preview}");
                                    }
                                } else if let (Some(val), Some(ty)) = (result_value, result_type) {
                                    bn_cli::output_line!("{val} : {ty}");
                                }
                            }
                            ExecutionOutcome::Failure { stdout, diagnostic } => {
                                rl.history_mut().record_failure(&submission);
                                if !stdout.is_empty() && !session.is_live() {
                                    bn_cli::output::write_output(&stdout);
                                }
                                if let Some(diag) = diagnostic {
                                    bn_cli::error_line!("{diag}");
                                }
                            }
                        }
                        buffer.clear();
                    }
                }
            }
            Err(ReadlineError::Interrupted) => {
                if buffer.is_empty() {
                    bn_cli::output_line!("{}", bn_catalog::text("cli", "msg.bnr_ctrl_c_hint"));
                } else {
                    bn_cli::output_line!("^C");
                    buffer.clear();
                }
            }
            Err(ReadlineError::Eof) => {
                if buffer.is_empty() {
                    break ExitCode::SUCCESS;
                }
                bn_cli::error_line!("{}", bn_catalog::text("cli", "err.bnr_source_incomplete"));
                break tool_error();
            }
            Err(err) => {
                bn_cli::error_line!("{}", source_read_error(&err));
                break tool_error();
            }
        }
    };

    if let Some(ref path) = history_file {
        let _ = rl.save_history(path);
    }

    status
}

fn repl_line_fits(buffer: &str, line: &str) -> bool {
    line.len().saturating_add(buffer.len()).saturating_add(1) <= SOURCE_BYTES
}

fn source_limit_error() -> String {
    bn_catalog::fill("cli", "err.bnr_source_limit", &[("limit", &SOURCE_BYTES)])
}

fn source_read_error(error: &dyn std::fmt::Display) -> String {
    bn_catalog::fill("cli", "err.bnr_source_read", &[("error", &error)])
}

enum PipedLine {
    End,
    Text(String),
    Oversized,
    InvalidEncoding,
}

fn read_piped_line(input: &mut impl BufRead) -> io::Result<PipedLine> {
    let mut bytes = Vec::new();
    // One extra byte distinguishes a line at the cap from a longer line.
    let probe_bytes = SOURCE_BYTES as u64 + 1;
    if io::Read::take(&mut *input, probe_bytes).read_until(b'\n', &mut bytes)? == 0 {
        return Ok(PipedLine::End);
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    } else if bytes.len() > SOURCE_BYTES {
        input.skip_until(b'\n')?;
        return Ok(PipedLine::Oversized);
    }
    Ok(String::from_utf8(bytes).map_or(PipedLine::InvalidEncoding, PipedLine::Text))
}

/// Writes what a piped turn printed, its preview or its diagnostic; `true`
/// when the turn failed.
fn report_piped_turn(outcome: ExecutionOutcome, out: &mut dyn Write, err: &mut dyn Write) -> bool {
    match outcome {
        ExecutionOutcome::Success {
            stdout,
            result_value,
            result_type,
            structured_preview,
            notices,
        } => {
            for notice in &notices {
                let _ = writeln!(err, "{notice}");
            }
            let _ = write!(out, "{stdout}");
            if let Some(preview) = structured_preview {
                if let Some(ty) = result_type {
                    let _ = writeln!(out, "{preview} : {ty}");
                } else {
                    let _ = writeln!(out, "{preview}");
                }
            } else if let (Some(val), Some(ty)) = (result_value, result_type) {
                let _ = writeln!(out, "{val} : {ty}");
            }
            false
        }
        ExecutionOutcome::Failure { stdout, diagnostic } => {
            let _ = write!(out, "{stdout}");
            if let Some(diag) = diagnostic {
                let _ = writeln!(err, "{diag}");
            }
            true
        }
    }
}

fn run_non_interactive(session: &mut ReplSession, options: &Options) -> ExitCode {
    let failed = run_piped(
        session,
        options,
        io::stdin().lock(),
        &mut bn_cli::output::RequestedOutput,
        &mut io::stderr(),
    );
    if failed {
        tool_error()
    } else {
        ExitCode::SUCCESS
    }
}

/// Runs the turns and commands read from `input`, one complete turn at a
/// time; `true` when any of them failed. `:quit` ends the input with success.
fn run_piped(
    session: &mut ReplSession,
    options: &Options,
    mut input: impl BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> bool {
    let mut buffer = String::new();
    let mut had_error = false;

    loop {
        let line = match read_piped_line(&mut input) {
            Ok(PipedLine::End) => break,
            Ok(PipedLine::Text(line)) if repl_line_fits(&buffer, &line) => line,
            Ok(rejected) => {
                let error = match rejected {
                    PipedLine::InvalidEncoding => {
                        bn_catalog::text("cli", "err.bnr_source_encoding").to_string()
                    }
                    _ => source_limit_error(),
                };
                let _ = writeln!(err, "{error}");
                buffer.clear();
                had_error = true;
                continue;
            }
            Err(error) => {
                let _ = writeln!(err, "{}", source_read_error(&error));
                return true;
            }
        };
        if buffer.is_empty() && is_meta_command(&line) {
            let default_interp = InterpreterOptions::default();
            match handle_meta_command_to(&line, session, options, &default_interp, out, err) {
                // `:quit` ends with success, as it always has.
                CommandAction::Quit => return false,
                CommandAction::Continue => {}
                CommandAction::Failure => had_error = true,
            }
            continue;
        }

        if buffer.is_empty() && line.trim().is_empty() {
            continue;
        }

        buffer.push_str(&line);
        buffer.push('\n');

        match session.classify(&buffer) {
            SubmissionCompleteness::Incomplete { .. } => {}
            SubmissionCompleteness::Invalid { diagnostic, .. } => {
                let source_file = SourceFile::new("<session-classify>", &buffer);
                let formatted = present_diagnostic(&diagnostic, &source_file, None, options);
                let _ = writeln!(err, "{formatted}");
                buffer.clear();
                had_error = true;
            }
            SubmissionCompleteness::Complete { .. } => {
                had_error |= report_piped_turn(session.execute(&buffer, options), out, err);
                buffer.clear();
            }
        }
    }

    if !buffer.is_empty() {
        let _ = writeln!(
            err,
            "{}",
            bn_catalog::text("cli", "err.bnr_source_incomplete")
        );
        return true;
    }
    had_error
}

#[cfg(test)]
#[path = "repl_tests.rs"]
mod tests;
