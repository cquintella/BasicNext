// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A provider set closes its providers when it is dropped: the resources a
//! program still holds are released at program end and worker teardown.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use bn_source::Span;
use bn_value::Value;

use super::{CoreContext, Provider, Providers};
use bn_diag::Diagnostic;

static CLOSED: AtomicUsize = AtomicUsize::new(0);

struct Closing;

impl Provider for Closing {
    fn call(
        &mut self,
        _core: &mut dyn CoreContext,
        _member: &str,
        _arguments: Vec<Value>,
        _span: Span,
    ) -> Result<Value, Diagnostic> {
        Ok(Value::Null)
    }

    fn close_all(&mut self) {
        CLOSED.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn dropping_a_provider_set_closes_each_provider() {
    let mut providers = Providers::default();
    providers.register("Closing", Arc::new(|| Box::new(Closing)));
    let before = CLOSED.load(Ordering::SeqCst);
    drop(providers.instantiate());
    assert_eq!(CLOSED.load(Ordering::SeqCst), before + 1);
}
