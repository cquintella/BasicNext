// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one owner of terminal restoration at process exit and on traps:
//! `HOST.Keyboard` gives the keyboard mode back first, then `HOST.Console`
//! flushes its output and resets cursor and colors. Each registers its own
//! restore here, so this module depends on neither.

use std::sync::{Once, OnceLock};

static KEYBOARD_RESTORE: OnceLock<fn()> = OnceLock::new();
static CONSOLE_RESTORE: OnceLock<fn()> = OnceLock::new();
static EXIT_HOOK: Once = Once::new();

/// Registers how `HOST.Keyboard` restores the terminal; installs the exit hook.
pub(crate) fn register_keyboard(restore: fn()) {
    let _ = KEYBOARD_RESTORE.set(restore);
    install_exit_hook();
}

/// Registers how `HOST.Console` restores the terminal; installs the exit hook.
pub(crate) fn register_console(restore: fn()) {
    let _ = CONSOLE_RESTORE.set(restore);
    install_exit_hook();
}

/// Restores the terminal: keyboard mode first, then console output state.
pub(crate) fn restore_all() {
    for restore in [&KEYBOARD_RESTORE, &CONSOLE_RESTORE] {
        if let Some(restore) = restore.get() {
            restore();
        }
    }
}

fn install_exit_hook() {
    EXIT_HOOK.call_once(|| super::register_atexit(restore_on_exit));
}

extern "C" fn restore_on_exit() {
    crate::ffi_boundary_abi::guarded((), restore_all);
}
