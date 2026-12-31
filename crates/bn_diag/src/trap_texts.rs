// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Shared string literals for runtime traps, numeric conversions and language intrinsics.
//!
//! One single source of truth used across `bn_interp`, `bn_llvm` and `bn_rt`.

/// "ASC requires a non-empty STRING"
pub const ASC_EMPTY_STRING: &str = "ASC requires a non-empty STRING";

/// "CHAR code is not a Unicode scalar"
pub const CHAR_NOT_UNICODE: &str = "CHAR code is not a Unicode scalar";

/// "integer exponent is too large"
pub const EXPONENT_TOO_LARGE: &str = "integer exponent is too large";

/// "integer exponent cannot be negative"
pub const EXPONENT_NEGATIVE: &str = "integer exponent cannot be negative";

/// "performing an integer operation"
pub const PERFORMING_INTEGER_OP: &str = "performing an integer operation";

/// "NAN and infinity cannot convert to an integer"
pub const NAN_OR_INF_TO_INT: &str = "NAN and infinity cannot convert to an integer";

/// "pointer element type does not match destination type"
pub const POINTER_TYPE_MISMATCH: &str = "pointer element type does not match destination type";

/// "cannot index a NULL pointer"
pub const NULL_POINTER_INDEX: &str = "cannot index a NULL pointer";

/// "binding was already released"
pub const BINDING_ALREADY_RELEASED: &str = "binding was already released";

/// "converting a value to INTEGER"
pub const CONVERTING_TO_INTEGER: &str = "converting a value to INTEGER";

/// "HOST.Args": what an index outside `HOST.Args` names in its diagnostic.
pub const HOST_ARGS_CONTEXT: &str = "HOST.Args";

/// "FOR STEP cannot be zero"
pub const FOR_STEP_ZERO: &str = bn_catalog::frontend::MSG_FOR_STEP_CANNOT_BE_ZERO;
/// "FLOAT64 value does not fit FLOAT32"
pub const FLOAT64_TO_FLOAT32: &str = bn_catalog::frontend::MSG_FLOAT64_VALUE_DOES_NOT_FIT_FLOAT32;
/// "vector dimension must be a non-negative size"
pub const VECTOR_DIMENSION_NEGATIVE: &str =
    bn_catalog::llvm::MSG_VECTOR_DIMENSION_MUST_BE_A_NON_NEGATIVE_SIZE;
/// "exit code must be in 0..255"
pub const EXIT_CODE_RANGE: &str = bn_catalog::frontend::MSG_EXIT_CODE_MUST_BE_IN_0_255;

/// The message of a class that uses itself while its `STATIC` fields wait for
/// their values. `class` may carry the
/// mark of its module, which the message leaves out.
#[must_use]
pub fn static_initialization_reentered(class: &str) -> String {
    let class = class.rsplit('.').next().unwrap_or(class);
    bn_catalog::format(
        bn_catalog::frontend::MSG_STATIC_INITIALIZATION_REENTERED,
        &[("class", &class)],
    )
}

#[cfg(test)]
#[path = "trap_texts_tests.rs"]
mod tests;
