//! The seam through which the semantic files below `expressions` type a
//! sub-expression. Calls, assignment targets and typed literals recurse into
//! expression typing; they depend on this trait, which `expressions`
//! implements, so no file depends on the file that calls it.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) trait ExpressionTyping {
    /// The type of `expression`, recording it in the model.
    fn expression(
        &mut self,
        expression: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic>;

    /// The type of `expression` where `expected` is required: a literal takes
    /// the expected type when it fits.
    fn expression_as(
        &mut self,
        expression: &Expression,
        expected: &Type,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic>;
}
