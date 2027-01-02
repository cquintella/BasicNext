// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Diagnostics of the lowering.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn ir_error(message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::IR_LOWERING,
        vec![("detail".into(), message.into().into())],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("IR lowering diagnostic schema is registered")
}

/// The text `key` of an operator the IR does not have.
pub(crate) fn unknown_operator(key: &str, operator: &str) -> String {
    bn_catalog::text("frontend", key).replace("{operator}", operator)
}
