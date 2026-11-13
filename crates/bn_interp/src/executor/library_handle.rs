// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Counting of a [`Value::LibraryHandle`]: the core finds the `handle` record
//! of the value's class in its library's binding descriptor and runs the
//! retain or release hook it names, through the library's provider. The core
//! names no library.

use super::*;

/// The two hooks of a descriptor `handle` record.
#[derive(Clone, Copy)]
pub(crate) enum HandleHook {
    Retain,
    Release,
}

impl Executor<'_, '_> {
    /// Runs `hook` on the library handle `id` of class `kind` of library
    /// `provider`.
    ///
    /// # Errors
    ///
    /// `USE_AFTER_RELEASE` (retain) or `DOUBLE_RELEASE` (release) when the
    /// library no longer holds `id`; `INVALID_IR` when no loaded descriptor
    /// counts the class, or its provider serves no such hook.
    pub(crate) fn library_handle_hook(
        &mut self,
        provider: &str,
        kind: &str,
        id: u64,
        hook: HandleHook,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let unbound = || {
            runtime_error(
                bn_diag::DiagId::INVALID_IR,
                bn_catalog::text("frontend", "msg.library_handle_unbound"),
                span,
            )
        };
        let module = self.module;
        let binding = module
            .library_bindings
            .iter()
            .find(|(module_id, _)| module.standard_library_of(**module_id) == Some(provider))
            .and_then(|(_, table)| table.handle(kind))
            .ok_or_else(unbound)?;
        let symbol = match hook {
            HandleHook::Retain => binding.retain.as_str(),
            HandleHook::Release => binding.release.as_str(),
        };
        let library = self.libraries.get_mut(provider).ok_or_else(unbound)?;
        match library.handle_hook(symbol, id) {
            Some(true) => Ok(()),
            Some(false) => Err(runtime_error(
                match hook {
                    HandleHook::Retain => bn_diag::DiagId::USE_AFTER_RELEASE,
                    HandleHook::Release => bn_diag::DiagId::DOUBLE_RELEASE,
                },
                bn_catalog::text("frontend", "msg.library_handle_released"),
                span,
            )),
            None => Err(unbound()),
        }
    }
}
