// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interpreter provider for `HOST.Keyboard` (`language/0.7/keyboard.md`).
//! Delegates all terminal/OS input to `bn_rt::keyboard_abi` (zero duplication).

use std::sync::atomic::{AtomicUsize, Ordering};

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

static ACTIVE_KEYBOARD_SESSIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default)]
pub(crate) struct KeyboardProvider {
    touched: bool,
}

impl KeyboardProvider {
    fn mark_active(&mut self) {
        if !self.touched {
            self.touched = true;
            ACTIVE_KEYBOARD_SESSIONS.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn release_session(&mut self) {
        if std::mem::replace(&mut self.touched, false)
            && ACTIVE_KEYBOARD_SESSIONS.fetch_sub(1, Ordering::AcqRel) == 1
        {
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

impl Provider for KeyboardProvider {
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let (operation, arity) = match member {
            "KeyAvailable" => (bn_catalog::keyboard::OP_KEY_AVAILABLE, 0),
            "PollKey" => (bn_catalog::keyboard::OP_POLL_KEY, 0),
            "IsDown" => (bn_catalog::keyboard::OP_IS_DOWN, 1),
            "Flush" => (bn_catalog::keyboard::OP_FLUSH, 0),
            _ => {
                return Err(runtime_error(
                    DiagId::HOST_CAPABILITY_UNAVAILABLE,
                    format!("{}.{member}", bn_catalog::keyboard::CAPABILITY),
                    span,
                ));
            }
        };
        require_arity(operation, &arguments, arity, span)?;
        if !core.host().policy().allows(POLICY_KEYBOARD) {
            return Ok(error_value(operation, KeyboardError::policy_denied()));
        }
        self.mark_active();
        match member {
            "KeyAvailable" => Ok(keyboard_key_available()
                .map_or_else(|err| error_value(operation, err), Value::Boolean)),
            "PollKey" => Ok(keyboard_poll_key().map_or_else(
                |err| error_value(operation, err),
                |key_code| Value::Integer(i128::from(key_code), IntegerType::Int32),
            )),
            "IsDown" => {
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
                Ok(keyboard_is_down(key_code)
                    .map_or_else(|err| error_value(operation, err), Value::Boolean))
            }
            "Flush" => {
                Ok(keyboard_flush()
                    .map_or_else(|err| error_value(operation, err), |()| Value::Null))
            }
            _ => Err(runtime_error(
                DiagId::HOST_CAPABILITY_UNAVAILABLE,
                format!("{}.{member}", bn_catalog::keyboard::CAPABILITY),
                span,
            )),
        }
    }

    fn close_all(&mut self) {
        self.release_session();
    }
}
