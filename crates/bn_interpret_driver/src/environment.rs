//! One HOST environment composition for every interpreter entrypoint (run,
//! eval, DAP): shipped providers, filesystem policy from the common options,
//! then the shared HOST runtime configuration.

use bn_cli::options::Options;
use bn_interp::HostEnv;

/// The providers this build ships. A `HostEnv` starts with **empty**
/// registries (the language alone); the binaries and tests add the shipped
/// `BN*` libraries and HOST capabilities through this trait, so the core
/// never names a provider.
pub trait HostEnvDefaults {
    #[must_use]
    fn with_default_providers(self) -> Self;
    #[must_use]
    fn with_default_providers_with_ffi(self, ffi_paths: &[std::path::PathBuf]) -> Self;
    #[must_use]
    fn with_live_stdout_hosts(self) -> Self;
}

impl HostEnvDefaults for HostEnv {
    fn with_default_providers(self) -> Self {
        self.with_default_providers_with_ffi(&[])
    }

    fn with_default_providers_with_ffi(self, ffi_paths: &[std::path::PathBuf]) -> Self {
        self.with_libraries(crate::libraries::default_libraries(ffi_paths))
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
    crate::libraries::prepare_program(arguments.first());
    let host = if options.sandbox {
        HostEnv::system(arguments)
            .with_default_providers_with_ffi(&interpreter.ffi_paths)
            .with_filesystem_roots(options.read_roots.clone(), options.write_roots.clone())?
    } else if interpreter.filesystem {
        HostEnv::system(arguments).with_default_providers_with_ffi(&interpreter.ffi_paths)
    } else {
        HostEnv::system(arguments)
            .with_default_providers_with_ffi(&interpreter.ffi_paths)
            .without_filesystem()
    };
    host.narrowed_by_startup()
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "environment_tests.rs"]
mod tests;
