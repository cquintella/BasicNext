// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The error of the lowering analysis: its target-support code, its detail and,
// when one instruction caused it, that instruction's source span, so that the
// target diagnostic points at the call or statement rather than at the entry
// point. The code is a typed `DiagId`: every error names its own, so no
// message is parsed to recover it.

use bn_diag::DiagId;
use bn_source::Span;
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LoweringError {
    id: DiagId,
    detail: String,
    span: Option<Span>,
}

impl LoweringError {
    /// An error caused by the instruction at `span`.
    pub(crate) fn at(id: DiagId, detail: String, span: Span) -> Self {
        Self {
            id,
            detail,
            span: Some(span),
        }
    }

    /// An error with no single instruction behind it (a function signature).
    pub(crate) fn unplaced(id: DiagId, detail: String) -> Self {
        Self {
            id,
            detail,
            span: None,
        }
    }

    pub(crate) fn id(&self) -> DiagId {
        self.id
    }

    pub(crate) fn detail(&self) -> &str {
        &self.detail
    }

    /// The span of the instruction that caused the error, if one did.
    pub(crate) fn span(&self) -> Option<Span> {
        self.span
    }
}

impl From<LoweringError> for String {
    fn from(error: LoweringError) -> Self {
        error.to_string()
    }
}

impl fmt::Display for LoweringError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.id.code(), self.detail)
    }
}

#[cfg(test)]
#[path = "lowering_error_tests.rs"]
mod tests;
