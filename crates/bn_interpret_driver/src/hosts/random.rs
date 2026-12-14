// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Random` — xorshift over the seed the host environment carries (a
//! forked dispatch worker derives its own seed).
#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // Moved verbatim from the core.

use bn_diag::Diagnostic;
use bn_source::Span;
use bn_value::Value;

use bn_interp::provider::{CoreContext, Provider};
use bn_interp::{
    integer_pub as integer, require_arity_pub as require_arity, runtime_error_pub as runtime_error,
};
use bn_types::FloatType;

pub(crate) const NAME: &str = "Random";

#[derive(Debug, Default)]
pub(crate) struct RandomProvider;

impl Provider for RandomProvider {
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let name = format!("HOST.Random.{member}");
        let arguments = &arguments;
        let name = name.as_str();
        match member {
            "Random" => {
                require_arity(name, arguments, 0, span)?;
                let state = bn_types::random::next_state(
                    core.host()
                        .random_state()
                        .load(std::sync::atomic::Ordering::Relaxed),
                );
                core.host()
                    .random_state()
                    .store(state, std::sync::atomic::Ordering::Relaxed);
                Ok(Value::Float(
                    bn_types::random::unit_interval(state),
                    FloatType::Float64,
                ))
            }
            "Seed" => {
                require_arity(name, arguments, 1, span)?;
                let (seed, _) = integer(&arguments[0], span)?;
                // `Seed` takes the value as INT64 (host.md); a wider literal was
                // rejected by analysis, so the low 64 bits are that value.
                #[allow(clippy::cast_possible_truncation)]
                let seed = seed as i64;
                core.host().random_state().store(
                    bn_types::random::seed_state(seed),
                    std::sync::atomic::Ordering::Relaxed,
                );
                Ok(Value::Null)
            }
            _ => Err(runtime_error(
                bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
                bn_catalog::fill(
                    "modules",
                    "msg.host_function_unavailable",
                    &[("name", &name)],
                ),
                span,
            )),
        }
    }
}
