//! Interpreter provider for the HOST configuration registry.

use bn_diag::{DiagId, Diagnostic};
use bn_interp::provider::{CoreContext, Provider};
use bn_interp::{
    require_arity_pub as require_arity, runtime_error_pub as runtime_error, type_mismatch,
};
use bn_source::Span;
use bn_types::HOST_CONFIG_GET;
use bn_value::{Value, shared_string};

pub(crate) const NAME: &str = "Config";

#[derive(Debug)]
pub(crate) struct ConfigProvider;

impl Provider for ConfigProvider {
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if member != "Get" {
            return Err(runtime_error(
                DiagId::HOST_CAPABILITY_UNAVAILABLE,
                format!("{}.{member}", bn_types::HOST_CONFIG),
                span,
            ));
        }
        require_arity(HOST_CONFIG_GET, &arguments, 1, span)?;
        let Value::String(key) = &arguments[0] else {
            return Err(type_mismatch(
                "STRING",
                bn_catalog::text("config", "registry.invalid_argument_type"),
                HOST_CONFIG_GET,
                span,
            ));
        };
        match core.host().policy().registry_get(key) {
            Ok(value) => Ok(Value::String(shared_string(value))),
            Err(error) => Ok(Value::error_report(
                error.code(),
                HOST_CONFIG_GET,
                error.message().to_owned(),
                String::new(),
            )),
        }
    }
}
