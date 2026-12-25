//! The `run` command over an already prepared program, and the execution
//! I/O it shares with `eval`: text or JSON v1 envelope, Jupyter input
//! notifications, HOST environment composition and exit classification.

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    process::ExitCode,
    sync::Arc,
};

use bn_cli::{
    diagnostics::{diagnostic_json, emit_frontend_warnings, present_diagnostic, render_diagnostic},
    frontend::{Frontend, load_frontend},
    options::{Options, OutputFormat},
    output::{language_error, log, module_index, tokens_text, tool_error},
};
use bn_diag::{DiagId, Diagnostic, Level};
use bn_frontend::{module_graph::ModuleGraph, token::Token};
use bn_interp::{execute_validated_with_host_emitter, run_failure::DiagnosticText};
use bn_source::SourceFile;

use crate::options::InterpreterOptions;

/// Prints a JSON v1 envelope holding one configuration error and returns
/// `exit_code`.
pub(crate) fn eval_json_error(
    code: &str,
    message: impl Into<String>,
    phase: &str,
    exit_code: u8,
) -> ExitCode {
    println!(
        "{}",
        serde_json::json!({
            "schema_version": 1, "ok": false, "exit_code": exit_code,
            "stdout": "", "stderr": "",
            "diagnostics": [{"code": code, "severity": "error", "phase": phase,
                "title": "Invalid eval configuration", "message": message.into(),
                "labels": [], "causes": [], "help": serde_json::Value::Null}],
        })
    );
    ExitCode::from(exit_code)
}

/// How a diagnostic that ends a task or a library callback is shown: as the one
/// that ends the program, against the module of `graph` it names, or `source`.
#[must_use]
pub fn run_diagnostics(
    source: SourceFile,
    graph: Option<Arc<ModuleGraph>>,
    options: Options,
) -> DiagnosticText {
    Arc::new(move |diagnostic| present_diagnostic(diagnostic, &source, graph.as_deref(), &options))
}

/// Prepares `options.path` and executes it.
#[must_use]
pub fn run(
    source: &SourceFile,
    tokens: &[Token],
    options: &Options,
    interpreter: &InterpreterOptions,
) -> ExitCode {
    let frontend = match load_frontend(source, options) {
        Ok(frontend) => frontend,
        Err(code) => return code,
    };
    run_loaded(source, tokens, options, interpreter, &frontend, None)
}

/// Executes an already prepared program (text or JSON v1 output).
///
/// `promotion` is the `EVAL_START_PROMOTED` diagnostic that `eval` built
/// when it ran a snippet as a complete program; `run` passes `None`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn run_loaded(
    source: &SourceFile,
    tokens: &[Token],
    options: &Options,
    interpreter: &InterpreterOptions,
    frontend: &Frontend,
    promotion: Option<&Diagnostic>,
) -> ExitCode {
    if emit_frontend_warnings(frontend, source, options) {
        if options.output_format == OutputFormat::Json {
            let diagnostics = frontend
                .warnings
                .iter()
                .filter_map(|warning| {
                    let module = frontend.graph.modules.get(module_index(warning.module.0))?;
                    Some(diagnostic_json(
                        &warning.diagnostic,
                        &module.source,
                        options,
                        "semantic",
                        Some(&frontend.graph),
                    ))
                })
                .collect::<Vec<_>>();
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 1,
                    "ok": false,
                    "exit_code": 1,
                    "stdout": "",
                    "stderr": "",
                    "diagnostics": diagnostics,
                })
            );
        }
        return language_error();
    }
    log(options.verbosity, 1, "lowering typed BN IR");
    let module = &frontend.validated;
    if interpreter.trace {
        log(
            options.verbosity.max(1),
            1,
            "executing IR entry point Start",
        );
    }
    if options.verbosity > 1 {
        print!("{}", tokens_text(tokens));
    }
    let executable = fs::canonicalize(&options.path)
        .map_or_else(|_| options.path.clone(), |path| path.display().to_string());
    let mut arguments = vec![executable];
    arguments.extend(options.program_arguments.iter().cloned());
    if let Some(promotion) = promotion {
        let level = options.warning_policy.level(DiagId::EVAL_START_PROMOTED);
        if level == Level::Error {
            if options.output_format == OutputFormat::Json {
                println!(
                    "{}",
                    serde_json::json!({
                        "schema_version": 1, "ok": false, "exit_code": 1,
                        "stdout": "", "stderr": "",
                        "diagnostics": [diagnostic_json(promotion, source, options, "cli", None)],
                    })
                );
            } else {
                eprintln!("{}", render_diagnostic(promotion, source, options));
            }
            return language_error();
        }
        if level == Level::Warn && options.output_format == OutputFormat::Text {
            eprintln!("{}", render_diagnostic(promotion, source, options));
        }
    }
    let mut host = match crate::environment::host_env(options, interpreter, arguments) {
        Ok(host) => host,
        Err(message) => {
            if options.output_format == OutputFormat::Json {
                return eval_json_error("CONFIG_INVALID", message, "config", 2);
            }
            eprintln!(
                "{}",
                bn_catalog::fill("config", "policy.config_invalid", &[("error", &message)])
            );
            return tool_error();
        }
    };
    if let Err(refusal) = crate::dynamic_providers::load_used_providers(frontend, &mut host) {
        if options.output_format == OutputFormat::Json {
            return eval_json_error(
                DiagId::LIBRARY_LOAD_REFUSED.code(),
                refusal.to_string(),
                "runtime",
                2,
            );
        }
        eprintln!("{}", bn_native_loader::format_diagnostic(&refusal));
        return tool_error();
    }
    let host = host.with_run_diagnostics(run_diagnostics(
        source.clone(),
        Some(Arc::clone(&frontend.graph)),
        options.clone(),
    ));
    let stdin = io::stdin();
    let (mut emitter, profiler_stats) = {
        let needs_emitter = interpreter.trace_events.is_some() || interpreter.profile.is_some();
        if needs_emitter {
            let mut em = bn_runtime_instrumentation::EventEmitter::new();
            if let Some(trace_path) = &interpreter.trace_events {
                let path = if trace_path.as_os_str() == "auto" || trace_path.as_os_str().is_empty()
                {
                    let mut p = std::path::PathBuf::from(&options.path);
                    p.set_extension("trace.ndjson");
                    p
                } else {
                    trace_path.clone()
                };
                match bn_runtime_instrumentation::TracerConsumer::to_file(&path, &options.path) {
                    Ok(consumer) => em.add_consumer(Box::new(consumer)),
                    Err(err) => eprintln!(
                        "{}",
                        bn_catalog::fill(
                            "cli",
                            "msg.trace_failed",
                            &[("path", &path.display()), ("error", &err)],
                        )
                    ),
                }
            }
            let profiler_stats = if interpreter.profile.is_some() {
                let profiler = bn_runtime_instrumentation::ProfilerConsumer::new();
                let stats = profiler.shared_stats();
                em.add_consumer(Box::new(profiler));
                Some(stats)
            } else {
                None
            };
            (Some(em), profiler_stats)
        } else {
            (None, None)
        }
    };
    if options.output_format == OutputFormat::Json {
        let mut output = Vec::new();
        let mut input = JupyterInput {
            input: stdin.lock(),
            notify: interpreter.jupyter_stdin,
        };
        let result = execute_validated_with_host_emitter(
            module,
            &mut input,
            &mut output,
            &host,
            emitter.as_mut(),
        );
        let mut diagnostics = frontend
            .warnings
            .iter()
            .filter_map(|warning| {
                let id = DiagId::from_code(warning.diagnostic.code)?;
                if options.warning_policy.level(id) == Level::Allow {
                    return None;
                }
                let module = frontend.graph.modules.get(module_index(warning.module.0))?;
                Some(diagnostic_json(
                    &warning.diagnostic,
                    &module.source,
                    options,
                    "semantic",
                    Some(&frontend.graph),
                ))
            })
            .collect::<Vec<_>>();
        if let Some(promotion) = promotion
            && options.warning_policy.level(DiagId::EVAL_START_PROMOTED) != Level::Allow
        {
            diagnostics.insert(0, diagnostic_json(promotion, source, options, "cli", None));
        }
        let (ok, exit_code) = match result {
            Ok(code) => (code == 0, code),
            Err(diagnostic) => {
                diagnostics.push(diagnostic_json(
                    &diagnostic,
                    source,
                    options,
                    "runtime",
                    Some(&frontend.graph),
                ));
                (false, bn_cli::output::runtime_error_status(diagnostic.code))
            }
        };
        let envelope = serde_json::json!({
            "schema_version": 1,
            "ok": ok,
            "exit_code": exit_code,
            "stdout": String::from_utf8_lossy(&output),
            "stderr": "",
            "diagnostics": diagnostics,
        });
        println!("{envelope}");
        if let (Some(format), Some(stats)) = (interpreter.profile, &profiler_stats) {
            let stats_map = stats
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match format {
                crate::options::ProfileFormat::Table => {
                    eprintln!("{}", bn_runtime_instrumentation::render_table(&stats_map));
                }
                crate::options::ProfileFormat::Json => {
                    eprintln!("{}", bn_runtime_instrumentation::render_json(&stats_map));
                }
            }
        }
        ExitCode::from(exit_code)
    } else {
        let host = host.with_hosts(crate::hosts::live_stdout_hosts());
        let mut stdout = io::BufWriter::with_capacity(
            bn_rt::MAX_PENDING_CONSOLE_BYTES,
            bn_rt::StandardStream::Output,
        );
        let mut input = JupyterInput {
            input: stdin.lock(),
            notify: interpreter.jupyter_stdin,
        };
        let run_result = execute_validated_with_host_emitter(
            module,
            &mut input,
            &mut stdout,
            &host,
            emitter.as_mut(),
        );
        let _ = stdout.flush();
        let code = match run_result {
            // Text lost where no statement was left to stop at.
            Ok(_) if bn_rt::report_lost_output() => ExitCode::FAILURE,
            Ok(code) => ExitCode::from(code),
            Err(diagnostic) => {
                eprintln!(
                    "{}",
                    present_diagnostic(&diagnostic, source, Some(&frontend.graph), options)
                );
                ExitCode::from(bn_cli::output::runtime_error_status(diagnostic.code))
            }
        };
        if let (Some(format), Some(stats)) = (interpreter.profile, &profiler_stats) {
            let stats_map = stats
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match format {
                crate::options::ProfileFormat::Table => {
                    eprintln!("{}", bn_runtime_instrumentation::render_table(&stats_map));
                }
                crate::options::ProfileFormat::Json => {
                    println!("{}", bn_runtime_instrumentation::render_json(&stats_map));
                }
            }
        }
        code
    }
}

#[derive(Debug)]
pub(crate) struct JupyterInput<R> {
    input: R,
    notify: bool,
}

impl<R: Read> Read for JupyterInput<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.input.read(buffer)
    }
}

impl<R: BufRead> BufRead for JupyterInput<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.input.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.input.consume(amount);
    }

    fn read_line(&mut self, line: &mut String) -> io::Result<usize> {
        if self.notify {
            eprintln!("\u{001e}BN_INPUT_REQUEST");
        }
        self.input.read_line(line)
    }
}
