// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Registry of the `BN*` library providers this build of `bn` ships. Each
//! library is its own crate (`bn_lib_*`) behind a Cargo feature; a build
//! without a feature simply does not register that library, and a program
//! importing it gets `LIBRARY_PROVIDER_UNAVAILABLE` at the first call.

use std::path::PathBuf;

use bn_interp::provider::Providers;

/// How the binary adds the libraries it was built with to every execution:
/// a `bni` assembled outside the core registers its libraries here, through
/// `cli::Protocols::libraries`. Set once, before any command runs.
static COMPOSITION: std::sync::OnceLock<fn(&mut Providers)> = std::sync::OnceLock::new();

/// Records the binary's library registration. The first call wins: a
/// process has one composition.
pub(crate) fn compose(register: fn(&mut Providers)) {
    let _ = COMPOSITION.set(register);
}

/// The libraries this build of `bn` ships.
#[must_use]
pub(crate) fn default_libraries(ffi_paths: &[PathBuf]) -> Providers {
    let _ = ffi_paths;
    #[allow(unused_mut)] // With no library feature the registry stays empty.
    let mut libraries = Providers::default();
    #[cfg(feature = "lib-math")]
    libraries.register(
        bn_lib_math::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_math::MathProvider)),
    );
    #[cfg(feature = "lib-json")]
    libraries.register(
        bn_lib_json::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_json::JsonProvider)),
    );
    libraries.register(
        bn_stdlib::log_library_name(),
        std::sync::Arc::new(log_library),
    );
    libraries.register(
        bn_stdlib::abi_c_library_name(),
        std::sync::Arc::new(abi_c_library),
    );
    #[cfg(feature = "lib-data")]
    libraries.register(
        bn_lib_data::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_data::DataProvider::default())),
    );
    #[cfg(feature = "lib-dispatch")]
    libraries.register(
        bn_lib_dispatch::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_dispatch::DispatchProvider)),
    );
    #[cfg(feature = "lib-web")]
    libraries.register(
        bn_lib_web::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_web::WebProvider::default())),
    );
    #[cfg(feature = "lib-crypto")]
    libraries.register(
        bn_lib_crypto::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_crypto::CryptoProvider::default())),
    );
    #[cfg(feature = "lib-compress")]
    libraries.register(
        bn_lib_compress::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_compress::CompressProvider::default())),
    );
    #[cfg(feature = "lib-sqlite")]
    libraries.register(
        bn_lib_sqlite::NAME,
        std::sync::Arc::new(|| Box::new(bn_lib_sqlite::SqliteProvider::default())),
    );
    #[cfg(feature = "lib-ffi")]
    {
        let paths = ffi_paths.to_vec();
        libraries.register(
            bn_lib_ffi::NAME,
            std::sync::Arc::new(move || Box::new(bn_lib_ffi::FfiProvider::new(paths.clone()))),
        );
    }
    if let Some(register) = COMPOSITION.get() {
        register(&mut libraries);
    }
    libraries
}

/// The log library, served by the thunks of its descriptor. A descriptor the
/// host cannot load answers every call with `LIBRARY_PROVIDER_UNAVAILABLE`.
fn log_library() -> Box<dyn bn_interp::provider::Provider> {
    let Ok(table) = bn_ir::binding::BindingTable::parse(bn_stdlib::log_binding_text()) else {
        return Box::new(Unloaded);
    };
    match bn_interp::native_provider::NativeProvider::load(
        bn_stdlib::log_library_name(),
        bn_stdlib::log_binding_path(),
        &table,
        bn_stdlib::library_thunk,
        bn_stdlib::struct_layout,
    ) {
        Ok(provider) => Box::new(provider),
        Err(_) => Box::new(Unloaded),
    }
}

/// The C probe, served by the thunk of its descriptor.
fn abi_c_library() -> Box<dyn bn_interp::provider::Provider> {
    let Ok(table) = bn_ir::binding::BindingTable::parse(bn_stdlib::abi_c_binding_text()) else {
        return Box::new(ProbeUnloaded);
    };
    match bn_interp::native_provider::NativeProvider::load(
        bn_stdlib::abi_c_library_name(),
        bn_stdlib::abi_c_binding_path(),
        &table,
        bn_stdlib::abi_c_thunk,
        bn_stdlib::struct_layout,
    ) {
        Ok(provider) => Box::new(provider),
        Err(_) => Box::new(ProbeUnloaded),
    }
}

struct ProbeUnloaded;

impl bn_interp::provider::Provider for ProbeUnloaded {
    fn call(
        &mut self,
        _core: &mut dyn bn_interp::provider::CoreContext,
        _member: &str,
        _arguments: Vec<bn_value::Value>,
        span: bn_source::Span,
    ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
        let name = bn_stdlib::abi_c_library_name();
        Err(bn_interp::runtime_error(
            bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
            bn_catalog::fill("modules", "msg.provider_unavailable", &[("name", &name)]),
            span,
        ))
    }
}

struct Unloaded;

impl bn_interp::provider::Provider for Unloaded {
    fn call(
        &mut self,
        _core: &mut dyn bn_interp::provider::CoreContext,
        _member: &str,
        _arguments: Vec<bn_value::Value>,
        span: bn_source::Span,
    ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
        let name = bn_stdlib::log_library_name();
        Err(bn_interp::runtime_error(
            bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
            bn_catalog::fill("modules", "msg.provider_unavailable", &[("name", &name)]),
            span,
        ))
    }
}

#[cfg(test)]
mod tests {
    use bn_interp::provider::{CoreContext, Provider, Providers};

    /// A library this crate does not know.
    struct Outside;

    impl Provider for Outside {
        fn call(
            &mut self,
            _core: &mut dyn CoreContext,
            _member: &str,
            _arguments: Vec<bn_value::Value>,
            _span: bn_source::Span,
        ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
            Ok(bn_value::Value::Null)
        }
    }

    fn register_outside(libraries: &mut Providers) {
        libraries.register("Outside", std::sync::Arc::new(|| Box::new(Outside)));
    }

    /// A binary built outside the core composes its libraries: the driver
    /// registers them beside its own, for every command.
    #[test]
    fn a_composed_library_is_registered() {
        super::compose(register_outside);
        let libraries = super::default_libraries(&[]).instantiate();
        assert!(libraries.contains_key("Outside"));
    }
}
