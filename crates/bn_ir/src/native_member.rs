// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A native member that no library serves, and the refusal of its program.

use bn_diag::{DiagId, Diagnostic, Label, LabelStyle};
use bn_source::Span;

use crate::Module;

/// An empty body in a class that `EXTENDS HOST.NativeHandle`, in a module
/// without a binding descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeWithoutLibrary {
    /// Qualified as the program names it: `Counter.Value`, `Meter.Counter.Value`.
    pub member: String,
    pub span: Span,
}

impl NativeWithoutLibrary {
    fn refusal(&self) -> Diagnostic {
        let detail = bn_catalog::fill(
            "modules",
            "loader.error.no_descriptor",
            &[("member", &self.member)],
        );
        Diagnostic::structured(
            DiagId::LIBRARY_LOAD_REFUSED,
            vec![("detail".into(), detail.into())],
            vec![Label {
                span: self.span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .expect("library load diagnostic schema is registered")
    }
}

impl Module {
    /// Refuses, before `Start`, a program with a native member that no
    /// library serves (0.7.md, "Shared-object resolution and refusals").
    ///
    /// # Errors
    ///
    /// `LIBRARY_LOAD_REFUSED` at the member.
    pub fn refuse_native_without_library(&self) -> Result<(), Diagnostic> {
        self.native_without_library
            .as_ref()
            .map_or(Ok(()), |member| Err(member.refusal()))
    }
}
