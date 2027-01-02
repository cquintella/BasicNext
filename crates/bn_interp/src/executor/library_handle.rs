// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Counting of a [`Value::LibraryHandle`]: the core finds the `handle` record
//! of the value's class in its library's binding descriptor and runs the
//! retain or release hook it names, through the library's provider. The core
//! names no library.

use super::*;

pub(crate) use crate::provider::HandleHook;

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
        if !(provider.is_empty() && kind == "Task") {
            let module = self.module;
            let binding = module
                .library_bindings
                .iter()
                .find(|(module_id, _)| module.standard_library_of(**module_id) == Some(provider))
                .and_then(|(_, table)| table.handle(kind))
                .ok_or_else(unbound)?;
            let bn_ir::binding::HandleBinding::Arc { .. } = binding;
        }
        if id == 0 {
            return Ok(());
        }
        if let Some(count) = self.borrowed_callback_handles.get_mut(&id) {
            return match hook {
                HandleHook::Retain => {
                    if *count == 0 {
                        Err(runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            bn_catalog::text("modules", "callback_handle.used_after_release"),
                            span,
                        ))
                    } else if let Some(next) = count.checked_add(1) {
                        *count = next;
                        Ok(())
                    } else {
                        Err(runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            bn_catalog::text("modules", "callback_handle.count_overflow"),
                            span,
                        ))
                    }
                }
                HandleHook::Release => {
                    if *count == 0 {
                        Err(runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            bn_catalog::text("modules", "callback_handle.released_twice"),
                            span,
                        ))
                    } else {
                        *count -= 1;
                        Ok(())
                    }
                }
            };
        }
        let oid = bn_rt::arc::ObjectId::from_bits(id);
        let site = bn_rt::arc::Site {
            line: u32::try_from(span.start().line).unwrap_or(u32::MAX),
            column: u32::try_from(span.start().column).unwrap_or(u32::MAX),
        };
        match hook {
            HandleHook::Retain => {
                self.arc.retain(oid, site).map(|_| ()).map_err(|err| {
                    runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                })
            }
            HandleHook::Release => {
                let last = self.arc.release(oid, site).map_err(|err| {
                    runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                })?;
                if last {
                    let (destructor, payload) =
                        self.arc.end_library_object(oid).unwrap_or_default();
                    bn_rt::ffi_boundary_abi::end_after(
                        || bn_abi::run_library_destructor(destructor, payload),
                        || self.arc.finish_destroy(oid),
                    )
                    .unwrap_or(Err(bn_rt::arc::ArcError::NotAlive(oid)))
                    .map_err(|err| {
                        runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                    })?;
                    // What a function the destructor called wrote.
                    crate::provider::CoreContext::forward_callback_output(self);
                }
                Ok(())
            }
        }
    }
}
