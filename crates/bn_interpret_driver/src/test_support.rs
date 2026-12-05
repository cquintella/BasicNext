// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one library composition every unit test registers: a process has
//! one composition (the first `libraries::compose` wins), so every test
//! that composes, directly or through `cli::main`, passes this function.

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

pub(crate) fn register_outside(libraries: &mut Providers) {
    libraries.register("Outside", std::sync::Arc::new(|| Box::new(Outside)));
}
