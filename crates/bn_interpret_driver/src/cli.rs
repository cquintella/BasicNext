// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `bni` command line: help, command selection, option handling, and the
//! large-stack thread the interpreter runs on. `bni/src/main.rs` only names
//! its version and the protocol servers and calls [`main`].

use std::process::ExitCode;

use bn_cli::{
    check::check,
    help::{BOOK_URL, COMMON_OPTIONS, option_error, tool_source},
    options::{Options, OutputFormat, parse_options},
    output::{emit_output, log, tokens_text, tool_error},
};

use crate::{eval::eval, options::InterpreterOptions, run::run};

const USAGE: &str =
    "usage: bni <eval|check|lex|run|lsp|dap|dap-console> [options] <file.bn>\ntry: bni --help";

/// What the binary brings to the driver: the protocol servers `bni lsp` and
/// `bni dap` start (passed in because `bn_dap` depends on this crate), and
/// the registration of the libraries the binary was built with, beside the
/// driver's own. A `bni` assembled outside the core composes its libraries
/// here; the core knows none of them.
#[derive(Clone, Copy, Debug)]
pub struct Protocols {
    /// Runs the language server; `Ok` carries the status `exit` ends the
    /// process with (LSP 3.17: success after `shutdown`, failure without).
    pub lsp: fn() -> Result<ExitCode, String>,
    pub dap: fn() -> Result<(), String>,
    pub libraries: fn(&mut bn_interp::provider::Providers),
}

/// The whole help, printed by `--help` and after an option error.
fn help_text(version: &str) -> String {
    format!(
        "\
{version}
usage: bni <eval|check|lex|run|lsp|dap|dap-console> [options] <file.bn> [-- program-args]

commands:
  eval    evaluate one source fragment (SOURCE or --stdin)
  check   validate lexer, parser, and semantics (the IDE Problems baseline)
  lex     print the token stream
  run     execute FUNCTION Start through typed BN IR
  lsp     serve Language Server Protocol over stdio
  dap     serve Debug Adapter Protocol over stdio
  dap-console <channel>
          the program terminal of a debug session (started by the editor)

options:
  --mode snippet|program     select eval fragment mode (eval only)
  --format text|json         select eval result format (eval only)
  --jupyter-stdin            announce INPUT requests on stderr (run/eval)
  -o, --output <file>        write the token stream of lex to <file>
  --trace                    report the execution entry point
  --no-filesystem            deny HOST.FileSystem (run only)
  --ffi-path <dir>           add an ordered dynamic library search directory (run only)
  --trace-events <file>      emit execution event trace to <file> (run only)
  --profile table|json       emit execution profile summary (run only)
{COMMON_OPTIONS}
 `bni eval` accepts SOURCE or --stdin; extra program arguments follow --.
 For file-oriented commands, HOST.Args[0] is the source path. Extra program arguments follow --.
 Compilation is `bnc [compile-options] <entry.bn>`.
See also: man bni
More information: {BOOK_URL}
"
    )
}

fn help(version: &str) -> ExitCode {
    bn_cli::output_line!("{}", help_text(version));
    ExitCode::SUCCESS
}

fn protocol(name: &str, result: Result<ExitCode, String>) -> ExitCode {
    match result {
        Ok(status) => status,
        Err(message) => {
            bn_cli::error_line!("error[{name}]: {message}");
            tool_error()
        }
    }
}

/// Runs `bni` with `arguments` (without the program name) on a BN program
/// thread (`bn_interp::spawn_program_thread`): the main thread's default
/// stack (1 MiB on Windows, 8 MiB on Unix) would make the recursion depth
/// platform-dependent; `version` is the line `--version` prints.
#[must_use]
pub fn main(version: &'static str, arguments: Vec<String>, protocols: Protocols) -> ExitCode {
    crate::libraries::compose(protocols.libraries);
    bn_cli::config::select_from_arguments(&arguments);
    bn_interp::spawn_program_thread("bni", move || command(version, arguments, protocols))
        .map_or_else(
            |error| {
                bn_cli::error_line!("error: cannot start the interpreter thread: {error}");
                tool_error()
            },
            // A panic keeps its message and exit status, as on the main thread.
            |thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            },
        )
}

fn command(version: &str, mut raw_args: Vec<String>, protocols: Protocols) -> ExitCode {
    let Some(first) = raw_args.first().cloned() else {
        return bn_cli::help::usage(USAGE);
    };
    match first.as_str() {
        "-h" | "--help" => return help(version),
        "-V" | "--version" => {
            bn_cli::output_line!("{version}");
            return ExitCode::SUCCESS;
        }
        "eval" => return eval(raw_args[1..].to_vec()),
        // A server reads no options, so nothing else would report a `--config`
        // that selects no file, and the program would run without its policy.
        "lsp" | "dap" => {
            if let Err(message) = bn_cli::config::config_path_from_arguments(&raw_args) {
                return option_error(&message, &help_text(version));
            }
            return if first == "lsp" {
                protocol("LSP", (protocols.lsp)())
            } else {
                protocol("DAP", (protocols.dap)().map(|()| ExitCode::SUCCESS))
            };
        }
        "dap-console" => return crate::dap_console::command(&raw_args[1..]),
        _ => {}
    }
    let (subcommand, args) = match first.as_str() {
        "check" | "lex" | "run" => {
            raw_args.remove(0);
            (first, raw_args)
        }
        _ => ("run".to_string(), raw_args),
    };
    let mut interpreter = InterpreterOptions::default();
    let options = match parse_options(args.into_iter(), &mut interpreter).and_then(|options| {
        interpreter_rules(&subcommand, &options, &interpreter).map(|()| options)
    }) {
        Ok(options) => options,
        Err(message) => return option_error(&message, &help_text(version)),
    };
    let (source, tokens) = match tool_source(&options) {
        Ok(read) => read,
        Err(code) => return code,
    };
    match subcommand.as_str() {
        "lex" => emit_output(tokens_text(&tokens), options.output.as_deref()),
        "check" => {
            if interpreter.trace {
                log(
                    options.verbosity.max(1),
                    1,
                    bn_catalog::text("cli", "check.no_trace"),
                );
            }
            check(&source, &tokens, &options)
        }
        _ => run(&source, &tokens, &options, &interpreter),
    }
}

/// The rules between interpreter options of a file command (`eval` has its
/// own): `--format` is for `bni eval`, and a sandbox needs the filesystem.
fn interpreter_rules(
    command: &str,
    options: &Options,
    interpreter: &InterpreterOptions,
) -> Result<(), String> {
    if interpreter.output_format != OutputFormat::Text {
        return Err(bn_catalog::text("cli", "option.format.eval_only").into());
    }
    if options.sandbox && !interpreter.filesystem {
        return Err(bn_catalog::text("cli", "option.sandbox.no_filesystem").into());
    }
    if command != "run" && interpreter.trace_events.is_some() {
        return Err(bn_catalog::text("cli", "option.trace_events.run_only").into());
    }
    if command != "run" && interpreter.profile.is_some() {
        return Err(bn_catalog::text("cli", "option.profile.run_only").into());
    }
    Ok(())
}
