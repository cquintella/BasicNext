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
