//! One HOST environment composition for every interpreter entrypoint (run,
//! eval, DAP): shipped providers, filesystem policy from the common options,
//! then the shared HOST runtime configuration.

use bn_cli::{frontend::Frontend, options::Options};
use bn_interp::HostEnv;
use bn_native_loader::LoadRefusal;

/// Why a program does not start; its text is what `bni run` writes.
#[derive(Debug)]
pub enum HostRefusal {
    /// The HOST runtime configuration or a sandbox root.
    Configuration(String),
    /// A native library the program uses.
    Library(LoadRefusal),
}

impl std::fmt::Display for HostRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&match self {
            Self::Configuration(error) => {
                bn_catalog::fill("config", "policy.config_invalid", &[("error", error)])
            }
            Self::Library(refusal) => bn_native_loader::format_diagnostic(refusal),
        })
    }
}

/// Builds the environment `program` runs in: that of [`host_env`] and the
/// native libraries the program uses.
///
/// # Errors
///
/// Returns why the program does not start (exit 2).
pub fn program_env(
    options: &Options,
    interpreter: &crate::options::InterpreterOptions,
    arguments: Vec<String>,
    program: &Frontend,
) -> Result<HostEnv, HostRefusal> {
    let mut host = host_env(options, interpreter, arguments).map_err(HostRefusal::Configuration)?;
    crate::dynamic_providers::load_used_providers(program, &mut host)
        .map_err(HostRefusal::Library)?;
    Ok(host)
}

/// The providers this build ships. A `HostEnv` starts with **empty**
/// registries (the language alone); the binaries and tests add the shipped
/// `BN*` libraries and HOST capabilities through this trait, so the core
/// never names a provider.
pub trait HostEnvDefaults {
    #[must_use]
    fn with_default_providers(self) -> Self;
    #[must_use]
    fn with_live_stdout_hosts(self) -> Self;
}

impl HostEnvDefaults for HostEnv {
    fn with_default_providers(self) -> Self {
        self.with_libraries(crate::libraries::default_libraries())
            .with_hosts(crate::hosts::default_hosts())
    }

    fn with_live_stdout_hosts(self) -> Self {
        self.with_hosts(crate::hosts::live_stdout_hosts())
    }
}

/// Builds the environment a program runs in: `arguments` become `HOST.Args`,
/// `--sandbox`/`--no-filesystem` shape filesystem access, and startup
/// settings narrow the policy exactly as `bn_rt_policy_init` does for a
/// compiled artifact.
///
/// # Errors
///
/// Returns the configuration message for invalid sandbox roots or a
/// malformed HOST configuration (both `CONFIG_INVALID`, exit 2).
pub fn host_env(
    options: &Options,
    interpreter: &crate::options::InterpreterOptions,
    arguments: Vec<String>,
) -> Result<HostEnv, String> {
    // A session has no arguments and no program file.
    let program = (!interpreter.invented_path && !arguments.is_empty())
        .then(|| std::path::Path::new(&options.path));
    let host = if options.sandbox {
        HostEnv::system(arguments)
            .with_default_providers()
            .with_ffi_paths(&interpreter.ffi_paths)
            .with_program_file(program)
            .with_filesystem_roots(options.read_roots.clone(), options.write_roots.clone())?
    } else if interpreter.filesystem {
        HostEnv::system(arguments)
            .with_default_providers()
            .with_ffi_paths(&interpreter.ffi_paths)
    } else {
        HostEnv::system(arguments)
            .with_default_providers()
            .with_ffi_paths(&interpreter.ffi_paths)
            .without_filesystem()
    };
    host.narrowed_by_startup()
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "environment_tests.rs"]
mod tests;
