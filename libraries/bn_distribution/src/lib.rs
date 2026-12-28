//! Static native-library composition shared by distribution binaries.
use bn_interp::native_provider::native_library_table;
use bn_interp::provider::{ProviderFactory, Providers};
use bn_ir::binding::BindingTable;

pub mod abi_c;
pub mod abi_shapes;
pub use abi_c::{
    abi_c_binding_path, abi_c_binding_text, abi_c_library_name, abi_c_struct_layout, abi_c_thunk,
};

/// Registers the native libraries served through generated ABI thunks.
pub fn register(libraries: &mut Providers) {
    register_linked(
        libraries,
        abi_c::abi_c_library_name(),
        &abi_c::probe_resolved_binding(),
        std::sync::Arc::new(abi_c_library),
    );
    register_linked(
        libraries,
        abi_shapes::abi_shapes_library_name(),
        &abi_shapes::shapes_resolved_binding(),
        std::sync::Arc::new(abi_shapes_library),
    );
}

/// Registers a library with the interface hash of its resolved descriptor.
fn register_linked(
    libraries: &mut Providers,
    name: &'static str,
    table: &BindingTable,
    factory: ProviderFactory,
) {
    match table.interface_hash {
        Some(hash) => libraries.register_linked(name, hash, factory),
        None => libraries.register(name, factory),
    }
}

/// The C probe, served by the thunk of its descriptor.
fn abi_c_library() -> Box<dyn bn_interp::provider::Provider> {
    native_library_table(
        abi_c::abi_c_library_name(),
        abi_c::abi_c_binding_path(),
        &abi_c::probe_resolved_binding(),
        abi_c::abi_c_thunk,
        abi_c::abi_c_struct_layout,
    )
}

/// The shapes probe, served by the thunks generated from its descriptor.
fn abi_shapes_library() -> Box<dyn bn_interp::provider::Provider> {
    native_library_table(
        abi_shapes::abi_shapes_library_name(),
        abi_shapes::abi_shapes_binding_path(),
        &abi_shapes::shapes_resolved_binding(),
        abi_shapes::abi_shapes_thunk,
        abi_shapes::abi_shapes_struct_layout,
    )
}
