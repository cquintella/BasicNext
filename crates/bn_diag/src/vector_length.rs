// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The `VECTOR_LENGTH_MISMATCH` of an assignment. A library member that takes
//! two vectors has its own texts (`library_stop`).

use bn_source::Span;

use crate::{DiagId, Diagnostic, Label, LabelStyle};

impl Diagnostic {
    /// Builds the `VECTOR_LENGTH_MISMATCH` of an assignment: the vector does not
    /// have the length its variable was declared with.
    ///
    /// # Panics
    ///
    /// Panics if the `VECTOR_LENGTH_MISMATCH` registry schema changes.
    #[must_use]
    pub fn vector_assignment_length(span: Span) -> Self {
        let args = [
            ("message", "vector_assignment.message"),
            ("cause", "vector_assignment.cause"),
            ("help", "vector_assignment.help"),
        ]
        .map(|(name, key)| (name.into(), bn_catalog::text("modules", key).into()));
        Self::structured(
            DiagId::VECTOR_LENGTH_MISMATCH,
            args.into(),
            vec![Label {
                span,
                style: LabelStyle::Primary,
                text: None,
            }],
        )
        .expect("vector-length-mismatch diagnostic schema")
    }
}
