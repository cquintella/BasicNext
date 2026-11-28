// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// The error of the lowering analysis: its message and, when one instruction
// caused it, that instruction's source span, so that the target diagnostic
// points at the call or statement rather than at the entry point.

use bn_source::Span;
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LoweringError {
    message: String,
    span: Option<Span>,
}

impl LoweringError {
    /// An error caused by the instruction at `span`.
    pub(crate) fn at(message: String, span: Span) -> Self {
        Self {
            message,
            span: Some(span),
        }
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    /// The span of the instruction that caused the error, if one did.
    pub(crate) fn span(&self) -> Option<Span> {
        self.span
    }
}

/// An error with no single instruction behind it (a function signature).
impl From<String> for LoweringError {
    fn from(message: String) -> Self {
        Self {
            message,
            span: None,
        }
    }
}

impl From<LoweringError> for String {
    fn from(error: LoweringError) -> Self {
        error.message
    }
}

impl fmt::Display for LoweringError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bn_source::Position;

    fn span_at(line: usize, column: usize) -> Span {
        let position = Position {
            source_id: Position::UNKNOWN_SOURCE,
            revision: Position::UNKNOWN_REVISION,
            offset: 0,
            line,
            column,
        };
        Span {
            start: position,
            end: position,
        }
    }

    #[test]
    fn lowering_error_keeps_the_instruction_span() {
        let error = LoweringError::at("detail".to_string(), span_at(7, 3));
        assert_eq!(error.span(), Some(span_at(7, 3)));
        assert_eq!(error.message(), "detail");
    }

    #[test]
    fn lowering_error_from_a_message_has_no_span() {
        let error = LoweringError::from("detail".to_string());
        assert_eq!(error.span(), None);
        assert_eq!(String::from(error), "detail");
    }
}
