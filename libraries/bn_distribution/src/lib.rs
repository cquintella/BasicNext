//! Static native-library composition shared by distribution binaries.
use bn_interp::provider::Providers;

/// Registers the native libraries served through generated ABI thunks.
pub fn register(libraries: &mut Providers) {
    libraries.register(
        bn_stdlib::log_library_name(),
        std::sync::Arc::new(log_library),
    );
    libraries.register(
        bn_stdlib::abi_c_library_name(),
        std::sync::Arc::new(abi_c_library),
    );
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
