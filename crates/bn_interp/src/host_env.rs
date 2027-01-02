// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Accessors, provider registration, and task forking for [`HostEnv`].

use std::sync::atomic::AtomicU64;

use crate::{HostEnv, LibraryFiles, provider};

impl HostEnv {
    /// Names the program file as the user wrote it (`HOST.Args` has its real
    /// path), or says that there is none.
    #[must_use]
    pub fn with_program_file(mut self, file: Option<&std::path::Path>) -> Self {
        self.policy.set_program_file(file);
        self
    }

    /// Filesystem policy in force for this host.
    #[must_use]
    pub fn filesystem(&self) -> &bn_rt::FsPolicy {
        self.policy.fs()
    }

    /// The execution policy in force for this host.
    #[must_use]
    pub fn policy(&self) -> &bn_rt::Policy {
        &self.policy
    }

    /// The policy `module` runs under: this host's, narrowed to the program's
    /// capability ceiling (0.7.md, "Capabilities a native library uses"). A
    /// library call and the process policy of the runtime use it, as in a
    /// compiled program, so a library reaches only what the ceiling holds.
    #[must_use]
    pub(crate) fn policy_for(&self, module: &bn_ir::Module) -> bn_rt::Policy {
        let mut policy = self.policy.clone();
        policy.install_ceiling(bn_ir::capability_ceiling(module));
        policy
    }

    /// The program's table of files native libraries hold open.
    #[must_use]
    pub fn library_files(&self) -> LibraryFiles {
        std::sync::Arc::clone(&self.library_files)
    }

    /// Applies the HOST runtime configuration to this environment.
    ///
    /// # Errors
    ///
    /// Returns the configuration error before any user code is executed.
    pub fn narrowed_by_startup(mut self) -> Result<Self, bn_rt::policy::ConfigError> {
        self.policy.narrow_from_startup()?;
        Ok(self)
    }

    /// Sets the `--ffi-path` directories, searched before the configured ones.
    #[must_use]
    pub fn with_ffi_paths(mut self, paths: &[std::path::PathBuf]) -> Self {
        self.policy.set_ffi_option_paths(paths);
        self
    }

    /// Replaces the library providers this host offers (CLI features, tests).
    #[must_use]
    pub fn with_libraries(mut self, libraries: provider::Providers) -> Self {
        self.libraries = libraries;
        self
    }

    /// Registers or replaces a single library provider factory on this host.
    #[must_use]
    pub fn with_library(
        mut self,
        name: impl Into<std::borrow::Cow<'static, str>>,
        factory: provider::ProviderFactory,
    ) -> Self {
        self.libraries.register(name, factory);
        self
    }

    /// Whether a provider for `name` is already registered on this host.
    #[must_use]
    pub fn has_library(&self, name: &str) -> bool {
        self.libraries.contains(name)
    }

    /// The interface hash of the provider of `name`, when it is linked into the
    /// binary ([`provider::Providers::register_linked`]).
    #[must_use]
    pub fn linked_interface(&self, name: &str) -> Option<[u8; 32]> {
        self.libraries.linked_interface(name)
    }

    /// Registers or replaces a single library provider factory in place.
    pub fn register_library(
        &mut self,
        name: impl Into<std::borrow::Cow<'static, str>>,
        factory: provider::ProviderFactory,
    ) {
        self.libraries.register(name, factory);
    }

    #[must_use]
    pub fn exec_allowed(&self) -> bool {
        self.policy.exec().allowed
    }

    #[must_use]
    pub fn exec_timeout(&self) -> std::time::Duration {
        self.policy.exec().timeout
    }

    #[must_use]
    pub fn exec_capture_limit(&self) -> usize {
        self.policy.exec().capture_limit
    }

    #[must_use]
    pub fn random_state(&self) -> &AtomicU64 {
        &self.random_state
    }

    /// Replaces the HOST capability providers this host offers.
    #[must_use]
    pub fn with_hosts(mut self, hosts: provider::Providers) -> Self {
        self.hosts = hosts;
        self
    }

    #[must_use]
    pub fn fork_for_task(&self) -> Self {
        let seed = self
            .random_state
            .fetch_add(0x9E37_79B9_7F4A_7C15, std::sync::atomic::Ordering::Relaxed)
            .max(1);
        Self {
            random_state: AtomicU64::new(seed),
            ..self.clone()
        }
    }

    /// Has `debugger` watch every run the program starts.
    #[must_use]
    pub fn with_debugger(mut self, debugger: std::sync::Arc<dyn crate::Debugger>) -> Self {
        self.debugger = Some(debugger);
        self
    }
}
