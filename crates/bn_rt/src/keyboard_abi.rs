// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Safe process-wide `HOST.Keyboard` runtime shared by `bn_rt` C ABI exports
//! and `bn_interpret_driver` (`language/0.7/keyboard.md`).

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, TryLockError};
use std::time::Instant;

use bn_core_text::keyboard::KeyboardState;
use bn_types::error_codes::keyboard as kb;

use crate::terminal::{
    RawKeyboardMode, drain_keyboard_input, enable_keyboard_raw, is_stdin_tty, raise_sigint,
    restore_keyboard_raw,
};

static KEYBOARD_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Structured keyboard operation error matching `HOST.Keyboard` portable codes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyboardError {
    pub code: i32,
    pub message: String,
    pub cause: String,
}

impl KeyboardError {
    #[must_use]
    pub fn policy_denied() -> Self {
        Self {
            code: kb::POLICY_DENIED,
            message: bn_catalog::keyboard::ERR_POLICY_DENIED.into(),
            cause: String::new(),
        }
    }

    fn not_a_tty() -> Self {
        Self {
            code: kb::NOT_A_TTY,
            message: bn_catalog::keyboard::ERR_NOT_A_TTY.into(),
            cause: String::new(),
        }
    }

    fn unsupported() -> Self {
        Self {
            code: kb::UNSUPPORTED,
            message: bn_catalog::keyboard::ERR_IS_DOWN_UNSUPPORTED.into(),
            cause: String::new(),
        }
    }

    fn io(error: &std::io::Error) -> Self {
        Self {
            code: kb::IO_ERROR,
            message: bn_catalog::keyboard::ERR_IO.into(),
            cause: error.to_string(),
        }
    }
}

struct KeyboardRuntime {
    raw_mode: Option<RawKeyboardMode>,
    state: KeyboardState,
    epoch: Instant,
}

impl KeyboardRuntime {
    fn new() -> Self {
        Self {
            raw_mode: None,
            state: KeyboardState::new(false),
            epoch: Instant::now(),
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn ensure_active(&mut self) -> Result<(), KeyboardError> {
        if self.raw_mode.is_some() {
            return Ok(());
        }
        if !is_stdin_tty() {
            return Err(KeyboardError::not_a_tty());
        }
        crate::terminal::session::register_keyboard(restore_keyboard_without_waiting);
        let mut mode = enable_keyboard_raw().map_err(|err| KeyboardError::io(&err))?;
        self.state.set_key_up_supported(mode.supports_key_up());
        let early_input = mode.take_early_input();
        let now_ms = self.now_ms();
        self.state.feed_bytes_at(&early_input, now_ms);
        self.raw_mode = Some(mode);
        KEYBOARD_ACTIVE.store(true, Ordering::Release);
        Ok(())
    }

    fn drain(&mut self) -> Result<(), KeyboardError> {
        self.ensure_active()?;
        let now_ms = self.now_ms();
        drain_keyboard_input(&mut self.state, now_ms).map_err(|err| KeyboardError::io(&err))
    }
}

fn process_keyboard() -> &'static Mutex<KeyboardRuntime> {
    static KEYBOARD: OnceLock<Mutex<KeyboardRuntime>> = OnceLock::new();
    KEYBOARD.get_or_init(|| Mutex::new(KeyboardRuntime::new()))
}

fn with_keyboard<T>(
    operation: impl FnOnce(&mut KeyboardRuntime) -> Result<T, KeyboardError>,
) -> Result<T, KeyboardError> {
    // Flush pending console output before activating raw/Kitty mode so protocol
    // sequences never interleave with buffered console frames or nest mutexes.
    if !KEYBOARD_ACTIVE.load(Ordering::Acquire) {
        let _ = crate::console::flush_process_console();
    }
    let (result, ctrl_c) = {
        let mut guard = process_keyboard()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let result = operation(&mut guard);
        let ctrl_c = guard.state.take_ctrl_c_requested();
        (result, ctrl_c)
    };
    if ctrl_c {
        restore_process_keyboard();
        raise_sigint();
    }
    result
}

/// Returns `Ok(true)` if at least one key is pending in the keyboard queue.
pub fn keyboard_key_available() -> Result<bool, KeyboardError> {
    with_keyboard(|rt| {
        rt.drain()?;
        Ok(rt.state.key_available())
    })
}

/// Removes and returns the next key code from the queue, or `0` (`KEY_NONE`) when empty.
pub fn keyboard_poll_key() -> Result<i32, KeyboardError> {
    with_keyboard(|rt| {
        rt.drain()?;
        Ok(rt.state.poll_key())
    })
}

/// Returns `Ok(true)` while `code` is held down, or `Err(UNSUPPORTED)` when key-up is unavailable.
pub fn keyboard_is_down(code: i32) -> Result<bool, KeyboardError> {
    with_keyboard(|rt| {
        rt.drain()?;
        rt.state
            .is_down(code)
            .ok_or_else(KeyboardError::unsupported)
    })
}

/// Discards all pending unread keys from the queue.
pub fn keyboard_flush() -> Result<(), KeyboardError> {
    with_keyboard(|rt| {
        rt.drain()?;
        rt.state.flush();
        Ok(())
    })
}

/// The terminal session's keyboard restore, run at process exit and on traps:
/// it never waits for the keyboard lock, which another thread may hold while
/// `exit` runs. When the lock is taken it restores from the modes the signal
/// handlers keep; the console's own restore, next, flushes its output.
fn restore_keyboard_without_waiting() {
    let mut guard = match process_keyboard().try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            crate::terminal::restore_published_keyboard_mode();
            return;
        }
    };
    if let Some(mode) = guard.raw_mode.take() {
        restore_keyboard_raw(&mode);
    }
    guard.state.reset_all();
    KEYBOARD_ACTIVE.store(false, Ordering::Release);
}

/// Restores original terminal keyboard mode and disables Kitty protocol if active.
pub fn restore_process_keyboard() {
    // Flush pending console frames before acquiring `process_keyboard()` so lock
    // ordering (`PROCESS_CONSOLE` -> released -> `process_keyboard()`) stays acyclic,
    // and perform `restore_keyboard_raw` under `process_keyboard()` so a concurrent
    // `enable_keyboard_raw()` cannot capture raw termios/console mode as `original`.
    if KEYBOARD_ACTIVE.load(Ordering::Acquire) {
        let _ = crate::console::flush_process_console();
    }
    let mut guard = process_keyboard()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(mode) = guard.raw_mode.take() {
        restore_keyboard_raw(&mode);
    }
    guard.state.reset_all();
    KEYBOARD_ACTIVE.store(false, Ordering::Release);
}
