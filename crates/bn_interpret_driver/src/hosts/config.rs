//! Interpreter provider for the HOST configuration registry.

use bn_diag::{DiagId, Diagnostic};
use bn_interp::provider::{CoreContext, Provider};
use bn_interp::{
    require_arity_pub as require_arity, runtime_error_pub as runtime_error, type_mismatch,
};
use bn_source::Span;
use bn_types::{HOST_CONFIG_GET, HOST_CONFIG_SET};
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
        let (operation, arity) = match member {
            "Get" => (HOST_CONFIG_GET, 1),
            "Set" => (HOST_CONFIG_SET, 2),
            _ => {
                return Err(runtime_error(
                    DiagId::HOST_CAPABILITY_UNAVAILABLE,
                    format!("{}.{member}", bn_types::HOST_CONFIG),
                    span,
                ));
            }
        };
        require_arity(operation, &arguments, arity, span)?;
        let policy = core.host().policy();
        let result = match arguments.as_slice() {
            [Value::String(key)] => policy
                .registry_get(key)
                .map(|value| Value::String(shared_string(value))),
            [Value::String(key), Value::String(value)] => {
                policy.registry_set(key, value).map(|()| Value::Null)
            }
            _ => {
                return Err(type_mismatch(
                    "STRING",
                    bn_catalog::text("config", "registry.invalid_argument_type"),
                    operation,
                    span,
                ));
            }
        };
        Ok(result.unwrap_or_else(|error| {
            Value::error_report(
                error.code(),
                operation,
                error.message().to_owned(),
                String::new(),
            )
        }))
    }
}
