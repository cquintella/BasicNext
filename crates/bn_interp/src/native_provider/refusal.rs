// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The diagnostics of a member that a provider cannot call.

use bn_diag::Diagnostic;
use bn_ir::binding::{NativeBinding, Receiver, receiver_word, result_word};
use bn_source::Span;

pub(super) fn missing(path: &str, symbol: &str) -> Diagnostic {
    invalid(
        path,
        bn_catalog::fill(
            "modules",
            "binding.error.missing_thunk",
            &[("symbol", &symbol)],
        ),
    )
}

pub(super) fn shape(path: &str, symbol: &str) -> Diagnostic {
    invalid(
        path,
        bn_catalog::fill(
            "modules",
            "binding.error.thunk_shape",
            &[("symbol", &symbol)],
        ),
    )
}

/// The member exists and agrees with its record; what is missing is the call in
/// `bni`, which has one for each shape it knows. The code that `bnc` generates
/// has no such list.
pub(super) fn without_call(path: &str, native: &NativeBinding) -> Diagnostic {
    let receiver = (native.receiver == Receiver::Instance).then(|| receiver_word(native.receiver));
    let parameters: Vec<&str> = receiver
        .into_iter()
        .chain(native.parameters.iter().map(|parameter| parameter.word()))
        .collect();
    invalid(
        path,
        bn_catalog::fill(
            "modules",
            "binding.error.no_call_shape",
            &[
                ("symbol", &native.symbol),
                ("parameters", &parameters.join(", ")),
                ("result", &result_word(native.result, &native.stops)),
            ],
        ),
    )
}

fn invalid(path: &str, detail: String) -> Diagnostic {
    let span = Span::unknown();
    match Diagnostic::structured(
        bn_diag::DiagId::BINDING_INVALID,
        vec![
            ("path".into(), path.into()),
            ("detail".into(), detail.into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    ) {
        Ok(diagnostic) => diagnostic,
        Err(text) => Diagnostic {
            code: bn_diag::DiagId::BINDING_INVALID.code(),
            message: text.into(),
            span,
            structured: None,
        },
    }
}
