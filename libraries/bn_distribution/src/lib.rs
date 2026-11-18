//! Static native-library composition shared by distribution binaries.
use bn_interp::provider::Providers;

pub mod abi_c;
pub use abi_c::{
    abi_c_binding_path, abi_c_binding_text, abi_c_library_name, abi_c_struct_layout, abi_c_thunk,
};

/// Registers the native libraries served through generated ABI thunks.
pub fn register(libraries: &mut Providers) {
    libraries.register(
        abi_c::abi_c_library_name(),
        std::sync::Arc::new(abi_c_library),
    );
}

/// The C probe, served by the thunk of its descriptor.
fn abi_c_library() -> Box<dyn bn_interp::provider::Provider> {
    let Ok(table) = bn_ir::binding::BindingTable::parse(abi_c::abi_c_binding_text()) else {
        return Box::new(ProbeUnloaded);
    };
    match bn_interp::native_provider::NativeProvider::load(
        abi_c::abi_c_library_name(),
        abi_c::abi_c_binding_path(),
        &table,
        abi_c::abi_c_thunk,
        abi_c::abi_c_struct_layout,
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
        let name = abi_c::abi_c_library_name();
        Err(bn_interp::runtime_error(
            bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
            bn_catalog::fill("modules", "msg.provider_unavailable", &[("name", &name)]),
            span,
        ))
    }
}
