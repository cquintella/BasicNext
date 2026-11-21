// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What every generated thunk does after it calls its symbol: turn the
//! status, the `NA` flag and the out-parameter into a [`Value`] or a
//! [`Failure`]. Generated code calls these by path, so a library needs no
//! copy of its own.

use super::{Failure, Value};
use crate::BN_NULL_ARGUMENT;

/// The arguments do not match the thunk's parameter list.
///
/// # Errors
///
/// Always: [`BN_NULL_ARGUMENT`].
pub const fn rejected() -> Result<Value, Failure> {
    Err(Failure {
        status: BN_NULL_ARGUMENT,
    })
}

/// A status-only call: 0 is success with no value.
///
/// # Errors
///
/// Returns the status when it is not 0.
pub const fn done(status: i32) -> Result<Value, Failure> {
    done_with(status, Value::None)
}

/// `T OR Error`: `value` when the status is 0.
///
/// # Errors
///
/// Returns the status when it is not 0.
pub const fn done_with(status: i32, value: Value) -> Result<Value, Failure> {
    if status == 0 {
        Ok(value)
    } else {
        Err(Failure { status })
    }
}

/// `T OR NA`: `value` when the status is 0, `NA` otherwise.
///
/// # Errors
///
/// Never; the shape has no error.
pub const fn done_or_na(status: i32, value: Value) -> Result<Value, Failure> {
    if status == 0 {
        Ok(value)
    } else {
        Ok(Value::NotAvailable)
    }
}

/// `T OR NA OR Error`: the status decides the error, then the flag `NA`.
///
/// # Errors
///
/// Returns the status when it is not 0.
pub const fn done_na_or_error(status: i32, na: u8, value: Value) -> Result<Value, Failure> {
    if status != 0 {
        Err(Failure { status })
    } else if na != 0 {
        Ok(Value::NotAvailable)
    } else {
        Ok(value)
    }
}

/// `Error OR NA`: `NA` when the status is 0, otherwise the failure on the report.
///
/// # Errors
///
/// Returns the status when it is not 0.
pub const fn done_error_or_na(status: i32) -> Result<Value, Failure> {
    if status == 0 {
        Ok(Value::NotAvailable)
    } else {
        Err(Failure { status })
    }
}

/// A boolean crossing as `int32_t`: any value but 0 is true.
#[must_use]
pub const fn flag(word: i32) -> bool {
    word != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_decides_success_na_and_failure() {
        assert_eq!(done(0), Ok(Value::None));
        assert_eq!(done(3), Err(Failure { status: 3 }));
        assert_eq!(done_with(0, Value::Int64(4)), Ok(Value::Int64(4)));
        assert_eq!(done_or_na(1, Value::Float64(1.0)), Ok(Value::NotAvailable));
        assert_eq!(done_or_na(0, Value::Float64(1.0)), Ok(Value::Float64(1.0)));
        assert_eq!(
            done_na_or_error(5, 1, Value::Boolean(true)),
            Err(Failure { status: 5 })
        );
        assert_eq!(
            done_na_or_error(0, 1, Value::Int64(1)),
            Ok(Value::NotAvailable)
        );
        assert_eq!(done_na_or_error(0, 0, Value::Int64(1)), Ok(Value::Int64(1)));
        assert!(flag(-1) && !flag(0));
        assert_eq!(
            rejected(),
            Err(Failure {
                status: BN_NULL_ARGUMENT
            })
        );
    }
}
