// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interpreter provider for `HOST.Keyboard` (`language/0.7/keyboard.md`).
//! Delegates all terminal/OS input to `bn_rt::keyboard_abi` (zero duplication).

use bn_diag::{DiagId, Diagnostic};
use bn_interp::provider::{CoreContext, Provider};
use bn_interp::{
    require_arity_pub as require_arity, runtime_error_pub as runtime_error, type_mismatch,
};
use bn_rt::keyboard_abi::{
    KeyboardError, keyboard_flush, keyboard_is_down, keyboard_key_available, keyboard_poll_key,
    restore_process_keyboard,
};
use bn_rt::policy::POLICY_KEYBOARD;
use bn_source::Span;
use bn_types::IntegerType;
use bn_value::Value;

pub(crate) const NAME: &str = "Keyboard";

/// Restores the terminal when the run that touched the keyboard ends: on
/// `close_all` or when dropped. A `bnr` session also restores at the end of
/// every turn (`bn_interp` session), so a REPL prompt never reads raw input.
#[derive(Debug, Default)]
pub(crate) struct KeyboardProvider {
    touched: bool,
}

impl KeyboardProvider {
    fn mark_active(&mut self) {
        self.touched = true;
    }

    fn release_session(&mut self) {
        if std::mem::replace(&mut self.touched, false) {
            restore_process_keyboard();
        }
    }
}

impl Drop for KeyboardProvider {
    fn drop(&mut self) {
        self.release_session();
    }
}

fn error_value(operation: &str, error: KeyboardError) -> Value {
    Value::error_report(error.code, operation, error.message, error.cause)
}

/// One `HOST.Keyboard` operation the provider serves.
#[derive(Clone, Copy)]
enum Operation {
    KeyAvailable,
    PollKey,
    IsDown,
    Flush,
}

/// Member name, catalog operation name, arity and operation: the one table
/// the provider dispatches on.
const OPERATIONS: [(&str, &str, usize, Operation); 4] = [
    (
        bn_catalog::keyboard::MEMBER_KEY_AVAILABLE,
        bn_catalog::keyboard::OP_KEY_AVAILABLE,
        0,
        Operation::KeyAvailable,
    ),
    (
        bn_catalog::keyboard::MEMBER_POLL_KEY,
        bn_catalog::keyboard::OP_POLL_KEY,
        0,
        Operation::PollKey,
    ),
    (
        bn_catalog::keyboard::MEMBER_IS_DOWN,
        bn_catalog::keyboard::OP_IS_DOWN,
        1,
        Operation::IsDown,
    ),
    (
        bn_catalog::keyboard::MEMBER_FLUSH,
        bn_catalog::keyboard::OP_FLUSH,
        0,
        Operation::Flush,
    ),
];

impl Provider for KeyboardProvider {
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Some(&(_, operation, arity, kind)) =
            OPERATIONS.iter().find(|(name, ..)| *name == member)
        else {
            return Err(runtime_error(
                DiagId::HOST_CAPABILITY_UNAVAILABLE,
                format!("{}.{member}", bn_catalog::keyboard::CAPABILITY),
                span,
            ));
        };
        require_arity(operation, &arguments, arity, span)?;
        if !core.host().policy().allows(POLICY_KEYBOARD) {
            return Ok(error_value(operation, KeyboardError::policy_denied()));
        }
        self.mark_active();
        let report = |err| error_value(operation, err);
        Ok(match kind {
            Operation::KeyAvailable => keyboard_key_available().map_or_else(report, Value::Boolean),
            Operation::PollKey => keyboard_poll_key().map_or_else(report, |key_code| {
                Value::Integer(i128::from(key_code), IntegerType::Int32)
            }),
            Operation::IsDown => {
                let Some(key_code) = (match arguments.as_slice() {
                    [Value::Integer(value, _)] => i32::try_from(*value).ok(),
                    _ => None,
                }) else {
                    return Err(type_mismatch(
                        "INTEGER",
                        bn_catalog::keyboard::ERR_INVALID_KEY_CODE,
                        operation,
                        span,
                    ));
                };
                keyboard_is_down(key_code).map_or_else(report, Value::Boolean)
            }
            Operation::Flush => keyboard_flush().map_or_else(report, |()| Value::Null),
        })
    }

    fn close_all(&mut self) {
        self.release_session();
    }
}
