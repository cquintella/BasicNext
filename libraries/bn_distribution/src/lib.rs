//! Static native-library composition shared by distribution binaries.
use bn_interp::provider::Providers;

pub mod abi_c;
pub mod abi_shapes;
pub use abi_c::{
    abi_c_binding_path, abi_c_binding_text, abi_c_library_name, abi_c_struct_layout, abi_c_thunk,
};

/// Registers the native libraries served through generated ABI thunks.
pub fn register(libraries: &mut Providers) {
    libraries.register(
        abi_c::abi_c_library_name(),
        std::sync::Arc::new(abi_c_library),
    );
    libraries.register(
        abi_shapes::abi_shapes_library_name(),
        std::sync::Arc::new(abi_shapes_library),
    );
}

/// The C probe, served by the thunk of its descriptor.
fn abi_c_library() -> Box<dyn bn_interp::provider::Provider> {
    native_library(
        abi_c::abi_c_library_name(),
        abi_c::abi_c_binding_path(),
        abi_c::abi_c_binding_text(),
        abi_c::abi_c_thunk,
        abi_c::abi_c_struct_layout,
    )
}

/// The shapes probe, served by the thunks generated from its descriptor.
fn abi_shapes_library() -> Box<dyn bn_interp::provider::Provider> {
    native_library(
        abi_shapes::abi_shapes_library_name(),
        abi_shapes::abi_shapes_binding_path(),
        abi_shapes::abi_shapes_binding_text(),
        abi_shapes::abi_shapes_thunk,
        abi_shapes::abi_shapes_struct_layout,
    )
}

/// A library served through thunks, or a provider that reports it
/// unavailable when its descriptor or a thunk does not load.
fn native_library(
    name: &'static str,
    path: &'static str,
    descriptor: &'static str,
    thunks: bn_interp::native_provider::ThunkLookup,
    fields: bn_interp::native_provider::FieldLookup,
) -> Box<dyn bn_interp::provider::Provider> {
    let Ok(table) = bn_ir::binding::BindingTable::parse(descriptor) else {
        return Box::new(Unloaded { name });
    };
    match bn_interp::native_provider::NativeProvider::load(name, path, &table, thunks, fields) {
        Ok(provider) => Box::new(provider),
        Err(_) => Box::new(Unloaded { name }),
    }
}

struct Unloaded {
    name: &'static str,
}

impl bn_interp::provider::Provider for Unloaded {
    fn call(
        &mut self,
        _core: &mut dyn bn_interp::provider::CoreContext,
        _member: &str,
        _arguments: Vec<bn_value::Value>,
        span: bn_source::Span,
    ) -> Result<bn_value::Value, bn_diag::Diagnostic> {
        let name = self.name;
        Err(bn_interp::runtime_error(
            bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
            bn_catalog::fill("modules", "msg.provider_unavailable", &[("name", &name)]),
            span,
        ))
    }
}
