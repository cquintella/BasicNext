//! The `build` command: shared frontend preparation, target support check
//! (`validate_for`), policy carrier, LLVM emission and artifact linking,
//! with every stage mirrored into the companion process log.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::ExitCode,
};

use bn_cli::{
    diagnostics::{emit_frontend_warnings, present_diagnostic},
    frontend::load_frontend,
    native_archive::{
        PreparedArchive, check_used_native_archives, prepare_used_native_archives,
        refuse_archive_outside_toolchain, refuse_chosen_native_code, report_load_refusal,
    },
    options::Options,
    output::{language_error, tool_error},
    process_log::{LogLevel, LogTarget, ProcessLog, companion_log},
};
use bn_llvm::{
    CompiledPolicy, DebugInfo, Target as LlvmTarget, lower_validated_module_with_link_metadata,
    validate_for,
};
use bn_source::SourceFile;

use crate::{
    artifact::{BuildDir, emit_build_output, product_path, report_build_dir_error},
    options::{BuildOptions, Optimization},
};

/// Where the process log goes (target-architecture.md, "Companion `.log`":
/// next to the product, or an explicit path): `--log-file` / `[logging] file`,
/// else `<product>.bnbuild.log` (`process_log::companion_log`).
///
/// # Errors
///
/// An explicit log path equal to the product would overwrite it.
fn process_log_target(options: &Options) -> Result<Option<LogTarget>, String> {
    if options.no_log {
        return Ok(None);
    }
    let product = product_path(options);
    match options.log_file.as_deref() {
        Some(path) if product.as_deref() == Some(Path::new(path)) => Err(format!(
            "--log-file {path} is the build output; choose another path"
        )),
        Some(path) => Ok(Some(LogTarget::Explicit(PathBuf::from(path)))),
        None => Ok(product
            .as_deref()
            .and_then(companion_log)
            .map(LogTarget::Companion)),
    }
}

/// Compiles `options.path` and writes the companion process log.
#[must_use]
pub fn build(source: &SourceFile, options: &Options, build_options: BuildOptions) -> ExitCode {
    let log_target = match process_log_target(options) {
        Ok(target) => target,
        Err(message) => {
            bn_cli::error_line!(
                "{}",
                bn_cli::diagnostics::tool_diagnostic(
                    bn_diag::DiagId::CONFIG_INVALID,
                    message,
                    &options.diagnostic_catalog,
                )
            );
            return tool_error();
        }
    };
    let mut process_log = ProcessLog::new(options.log_level);
    process_log.event(
        LogLevel::Info,
        "pipeline",
        "start",
        format!(
            "target={:?} output={:?}",
            build_options.target, options.output
        ),
    );
    let result = build_inner(source, options, build_options, &mut process_log);
    process_log.event(
        if result == ExitCode::SUCCESS {
            LogLevel::Warn
        } else {
            LogLevel::Error
        },
        "diagnostic",
        "summary",
        format!(
            "errors={} warnings={} exit={result:?}",
            usize::from(result != ExitCode::SUCCESS),
            process_log.warning_count()
        ),
    );
    process_log.event(
        if result == ExitCode::SUCCESS {
            LogLevel::Info
        } else {
            LogLevel::Error
        },
        "pipeline",
        "end",
        format!("exit={result:?}"),
    );
    if process_log.finish(log_target.as_ref()) {
        return tool_error();
    }
    result
}

#[allow(clippy::too_many_lines)] // Build stage events stay adjacent to their real transitions.
fn build_inner(
    source: &SourceFile,
    options: &Options,
    build_options: BuildOptions,
    process_log: &mut ProcessLog,
) -> ExitCode {
    process_log.event(
        LogLevel::Info,
        "frontend",
        "start",
        "load and analyze modules",
    );
    let frontend = match load_frontend(source, options) {
        Ok(frontend) => frontend,
        Err(code) => {
            process_log.event(
                LogLevel::Error,
                "frontend",
                "fail",
                format!("exit={code:?}"),
            );
            return code;
        }
    };
    if options.sandbox
        && let Err(refusal) = refuse_chosen_native_code(&frontend)
    {
        return report_load_refusal(&refusal);
    }
    let prefer_release = build_options.optimization.prefers_release();
    let emit_llvm = options.emit == Some(bn_cli::options::Emit::Llvm);
    let mut build_dir = None;
    let mut prepared_archives: BTreeMap<String, PreparedArchive> = BTreeMap::new();
    if !build_options.dynamic_libraries {
        if emit_llvm {
            if let Err(diagnostic) = check_used_native_archives(&frontend, options, prefer_release)
            {
                bn_cli::error_line!(
                    "{}",
                    present_diagnostic(&diagnostic, source, Some(&frontend.graph), options)
                );
                return language_error();
            }
        } else {
            let dir = match BuildDir::for_source(Path::new(&options.path)) {
                Ok(dir) => dir,
                Err(error) => {
                    report_build_dir_error(&error);
                    return tool_error();
                }
            };
            let providers_dir = match dir.subdir("providers") {
                Ok(providers_dir) => providers_dir,
                Err(error) => {
                    report_build_dir_error(&error);
                    return tool_error();
                }
            };
            match prepare_used_native_archives(
                &frontend,
                options,
                prefer_release,
                Some(&providers_dir),
            ) {
                Ok(prepared) => {
                    if options.sandbox
                        && let Err(refusal) = refuse_archive_outside_toolchain(&prepared)
                    {
                        return report_load_refusal(&refusal);
                    }
                    prepared_archives = prepared;
                    build_dir = Some(dir);
                }
                Err(diagnostic) => {
                    bn_cli::error_line!(
                        "{}",
                        present_diagnostic(&diagnostic, source, Some(&frontend.graph), options)
                    );
                    return language_error();
                }
            }
        }
    }
    process_log.event(
        LogLevel::Info,
        "frontend",
        "success",
        "semantic analysis complete",
    );
    process_log.mirror_frontend_diagnostics(&frontend);
    let roots = frontend
        .graph
        .roots
        .iter()
        .map(|root| format!("{} ({})", root.path.display(), root.provenance.label()))
        .collect::<Vec<_>>();
    process_log.event(
        LogLevel::Debug,
        "config",
        "snapshot",
        format!(
            "target={:?} opt={:?} log_level={:?} no_log={} bn_home={} module_roots={roots:?}",
            build_options.target,
            build_options.optimization,
            options.log_level,
            options.no_log,
            std::env::var_os("BN_HOME").is_some_and(|value| !value.is_empty()),
        ),
    );
    let resolved = frontend
        .graph
        .modules
        .iter()
        .filter(|module| module.id != frontend.graph.root)
        .map(|module| {
            let origin = module.root.as_ref().map_or_else(
                || "unresolved".to_string(),
                |root| format!("{} ({})", root.path.display(), root.provenance.label()),
            );
            format!("{} <- {origin}", module.source.name)
        })
        .collect::<Vec<_>>();
    process_log.event(
        LogLevel::Debug,
        "frontend",
        "module-roots",
        format!("resolved={resolved:?}"),
    );
    process_log.event(
        LogLevel::Debug,
        "frontend",
        "modules",
        format!(
            "count={} names={:?}",
            frontend.graph.modules.len(),
            frontend
                .graph
                .modules
                .iter()
                .map(|module| module.source.name.as_str())
                .collect::<Vec<_>>()
        ),
    );
    if emit_frontend_warnings(&frontend, source, options) {
        process_log.event(
            LogLevel::Error,
            "frontend",
            "fail",
            "warning promoted to error",
        );
        return language_error();
    }
    process_log.event(LogLevel::Info, "lower", "start", "lower and validate IR");
    let module = &frontend.validated;
    process_log.event(LogLevel::Info, "lower", "success", "validated IR ready");
    if let Err(error) = validate_for(module, LlvmTarget::Native) {
        process_log.event(
            LogLevel::Error,
            "validate_for",
            "fail",
            bn_catalog::fill(
                "cli",
                "log.diagnostic_position",
                &[
                    ("code", &error.code),
                    ("source", &error.span.start().source_id.0),
                    ("line", &error.span.start().line),
                    ("column", &error.span.start().column),
                ],
            ),
        );
        bn_cli::error_line!(
            "{}",
            bn_cli::diagnostics::present_diagnostic(&error, source, Some(&frontend.graph), options)
        );
        return tool_error();
    }
    process_log.event(
        LogLevel::Info,
        "validate_for",
        "success",
        "target support accepted",
    );
    process_log.event(LogLevel::Info, "llvm_emit", "start", "emit target LLVM");
    let policy = CompiledPolicy {
        sandboxed: options.sandbox,
        read_roots: options
            .read_roots
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        write_roots: options
            .write_roots
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        dynamic_libraries: build_options.dynamic_libraries,
    };
    // `-g`: every loaded source by the id its spans carry, as an absolute
    // path so debuggers find it from any working directory.
    let debug = build_options.debug.then(|| DebugInfo {
        sources: frontend
            .graph
            .modules
            .iter()
            .map(|module| {
                let path =
                    std::fs::canonicalize(&module.path).unwrap_or_else(|_| module.path.clone());
                (module.source.source_id, path)
            })
            .collect(),
        entry: frontend
            .graph
            .modules
            .iter()
            .find(|module| module.id == frontend.graph.root)
            .map_or(source.source_id, |module| module.source.source_id),
        optimized: build_options.optimization != Optimization::None,
        format: DebugInfo::format_for(),
    });
    // Runtime traps print what `bni` prints: the same renderer, catalog,
    // and source; the text is rendered here, not in the program.
    let result = match lower_validated_module_with_link_metadata(
        module,
        &policy,
        &|diagnostic| {
            bn_cli::diagnostics::present_diagnostic(
                diagnostic,
                source,
                Some(&frontend.graph),
                options,
            )
        },
        debug.as_ref(),
    ) {
        Ok((llvm, link_metadata)) => {
            process_log.event(LogLevel::Info, "llvm_emit", "success", "LLVM emitted");
            if options.emit != Some(bn_cli::options::Emit::Llvm) {
                process_log.event(LogLevel::Info, "link", "start", "write artifact");
            }
            emit_build_output(
                llvm,
                &link_metadata,
                options,
                build_options,
                build_dir,
                &prepared_archives,
                process_log,
            )
        }
        Err(message) => {
            process_log.event(
                LogLevel::Error,
                "llvm_emit",
                "fail",
                format!("error={message}"),
            );
            bn_cli::error_line!("error[{message}]");
            tool_error()
        }
    };
    process_log.event(
        if result == ExitCode::SUCCESS {
            LogLevel::Info
        } else {
            LogLevel::Error
        },
        "link",
        if result == ExitCode::SUCCESS {
            "success"
        } else {
            "fail"
        },
        format!("exit={result:?}"),
    );
    result
}
