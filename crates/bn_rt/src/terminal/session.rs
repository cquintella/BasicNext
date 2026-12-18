// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one owner of terminal restoration at process exit and on traps:
//! `HOST.Keyboard` gives the keyboard mode back first, then `HOST.Console`
//! flushes its output and resets cursor and colors. Each registers its own
//! restore here, so this module depends on neither.

use std::sync::{Once, OnceLock};

/// The registered restores, run in their fixed order; the first registration
/// of each kind stays.
struct Restorers {
    keyboard: OnceLock<fn()>,
    console: OnceLock<fn()>,
}

impl Restorers {
    const fn new() -> Self {
        Self {
            keyboard: OnceLock::new(),
            console: OnceLock::new(),
        }
    }

    fn set_keyboard(&self, restore: fn()) {
        let _ = self.keyboard.set(restore);
    }

    fn set_console(&self, restore: fn()) {
        let _ = self.console.set(restore);
    }

    /// Keyboard mode first, then console output state.
    fn run(&self) {
        for restore in [&self.keyboard, &self.console] {
            if let Some(restore) = restore.get() {
                restore();
            }
        }
    }
}

static RESTORERS: Restorers = Restorers::new();
static EXIT_HOOK: Once = Once::new();

/// Registers how `HOST.Keyboard` restores the terminal; installs the exit hook.
pub(crate) fn register_keyboard(restore: fn()) {
    RESTORERS.set_keyboard(restore);
    install_exit_hook();
}

/// Registers how `HOST.Console` restores the terminal; installs the exit hook.
pub(crate) fn register_console(restore: fn()) {
    RESTORERS.set_console(restore);
    install_exit_hook();
}

/// Restores the terminal: keyboard mode first, then console output state.
pub(crate) fn restore_all() {
    RESTORERS.run();
}

fn install_exit_hook() {
    EXIT_HOOK.call_once(|| super::register_atexit(restore_on_exit));
}

extern "C" fn restore_on_exit() {
    crate::ffi_boundary_abi::guarded((), restore_all);
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
