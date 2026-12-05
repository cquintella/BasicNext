// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The seam through which the builder files below `expressions` lower a
//! sub-expression. Resolving a place (`a[i + 1]`) and building a `STRUCT`
//! literal recurse into expression lowering; they depend on this trait, which
//! `expressions` implements, so no file depends on the file that calls it.

#[allow(clippy::wildcard_imports)]
use super::*;

pub(crate) trait ExpressionLowering {
    /// Lowers `expression` to the value that holds its result.
    fn expression(&mut self, expression: &Expression) -> Result<ValueId, Diagnostic>;
}
