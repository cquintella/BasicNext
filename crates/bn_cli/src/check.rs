//! The `check` command: prepare (lex, parse, semantic, lower, validate) and
//! optionally emit one frontend artifact. The IDE Problems baseline is
//! defined as this command's diagnostics.

use std::process::ExitCode;

use bn_frontend::token::Token;
use bn_source::SourceFile;

use crate::{
    diagnostics::{emit_frontend_warnings, present_diagnostic},
    frontend::{Frontend, load_frontend},
    native_archive::check_used_native_archives,
    options::{Emit, Options},
    output::{colorize, language_error, module_index, tokens_text, tool_error},
    static_library::CHECK_PREFERS_RELEASE,
};

/// The `--emit` artifact of a prepared program (tokens, AST, typed AST or
/// validated BN IR), shared by `check` and the compiler's `--emit`.
///
/// # Errors
///
/// Prints the message and returns the tool-error exit code when the
/// executable module has no semantic model.
pub fn frontend_artifact(
    frontend: &Frontend,
    tokens: &[Token],
    emit: Emit,
) -> Result<String, ExitCode> {
    let Some(semantic_model) = frontend.models.get(module_index(frontend.graph.root.0)) else {
        crate::error_line!("error: missing semantic model for the executable module");
        return Err(tool_error());
    };
    Ok(match emit {
        Emit::Tokens => tokens_text(tokens),
        Emit::Ast => format!("{:#?}\n", frontend.root_program()),
        Emit::TypedAst => format!("{:#?}\n{semantic_model:#?}\n", frontend.root_program()),
        Emit::Ir => format!("{:#?}\n", frontend.validated.as_module()),
        Emit::Llvm => {
            crate::error_line!("error: --emit llvm is a compiler option (bnc --emit llvm)");
            return Err(tool_error());
        }
    })
}

#[must_use]
pub fn check(source: &SourceFile, tokens: &[Token], options: &Options) -> ExitCode {
    if options.output.is_some() {
        crate::error_line!(
            "error: {}",
            bn_catalog::text("cli", "option.output.lex_only")
        );
        return tool_error();
    }
    let frontend = match load_frontend(source, options) {
        Ok(frontend) => frontend,
        Err(code) => return code,
    };
    if let Err(diagnostic) = check_used_native_archives(&frontend, options, CHECK_PREFERS_RELEASE) {
        crate::error_line!(
            "{}",
            present_diagnostic(&diagnostic, source, Some(&frontend.graph), options)
        );
        return language_error();
    }
    if emit_frontend_warnings(&frontend, source, options) {
        return language_error();
    }
    if options.verbosity > 1 {
        crate::output::write_output(&tokens_text(tokens));
    }
    crate::output_line!(
        "{}",
        colorize(
            &format!(
                "{}: lexical, syntax, and semantic checks passed",
                source.name
            ),
            options.color
        )
    );
    ExitCode::SUCCESS
}
