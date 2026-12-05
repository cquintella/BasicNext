// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The entry point (0.7.md, "Entry point"): `Start` takes no parameters and
//! returns `VOID`, `INTEGER` or `VOID OR Error`, checked before any backend
//! runs or builds the program.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;
use bn_types::IntegerType;

/// `INVALID_START` on the declaration of `Start` (`span`) unless it takes no
/// parameters and returns one of the three entry types.
pub(crate) fn validate_entry(
    parameters: usize,
    return_type: Option<&Type>,
    span: Span,
) -> Result<(), Diagnostic> {
    if parameters != 0 {
        return Err(error(
            DiagId::INVALID_START,
            bn_catalog::text("frontend", "msg.start_parameters"),
            span,
        ));
    }
    if !return_type.is_some_and(is_entry_type) {
        return Err(error(
            DiagId::INVALID_START,
            bn_catalog::text("frontend", "msg.start_return_type"),
            span,
        ));
    }
    Ok(())
}

fn is_void(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "VOID")
}

fn is_error(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name == "Error")
}

/// `VOID`, `INTEGER` (`INT32`, the C `int` of `main`) or `VOID OR Error`.
fn is_entry_type(ty: &Type) -> bool {
    match ty {
        Type::Integer(IntegerType::Int32) => true,
        Type::Alternative(alternatives) => {
            alternatives.len() == 2
                && alternatives.iter().any(is_void)
                && alternatives.iter().any(is_error)
        }
        other => is_void(other),
    }
}
