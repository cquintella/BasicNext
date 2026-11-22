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
        let module = self.module;
        let binding = module
            .library_bindings
            .iter()
            .find(|(module_id, _)| module.standard_library_of(**module_id) == Some(provider))
            .and_then(|(_, table)| table.handle(kind))
            .ok_or_else(unbound)?;
        let (retain_sym, release_sym) = match binding {
            bn_ir::binding::HandleBinding::Arc { .. } => {
                if id == 0 {
                    return Ok(());
                }
                let oid = bn_rt::arc::ObjectId::from_bits(id);
                let site = bn_rt::arc::Site {
                    line: u32::try_from(span.start.line).unwrap_or(u32::MAX),
                    column: u32::try_from(span.start.column).unwrap_or(u32::MAX),
                };
                return match hook {
                    HandleHook::Retain => self.arc.retain(oid, site).map(|_| ()).map_err(|err| {
                        runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                    }),
                    HandleHook::Release => {
                        let last = self.arc.release(oid, site).map_err(|err| {
                            runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                        })?;
                        if last
                            && let Some((destructor, payload)) = self.arc.library_destructor(oid)
                        {
                            if let Some(destructor) = destructor {
                                let ptr = std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>(
                                    usize::try_from(payload)
                                        .expect("a registered address fits usize"),
                                );
                                destructor(ptr);
                            }
                            self.arc.finish_destroy(oid).map_err(|err| {
                                runtime_error(bn_diag::DiagId::INVALID_IR, err.to_string(), span)
                            })?;
                        }
                        Ok(())
                    }
                };
            }
            bn_ir::binding::HandleBinding::Hooks { retain, release } => {
                (retain.clone(), release.clone())
            }
        };
        let symbol = match hook {
            HandleHook::Retain => retain_sym,
            HandleHook::Release => release_sym,
        };
        let policy = self.host.policy().clone();
        let console = self.module.console_import.is_some();
        let filesystem = self.module.filesystem_import.is_some();
        if let Some(native) = self.libraries.get(provider).and_then(|p| p.as_native()) {
            let answered = native.handle_hook_hosted_shared(
                &symbol,
                id,
                crate::provider::HookHost {
                    output: self.output,
                    policy,
                    console,
                    filesystem,
                },
            );
            return match answered {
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
            };
        }
        let name = self
            .libraries
            .keys()
            .find(|key| **key == provider)
            .copied()
            .ok_or_else(&unbound)?;
        let mut library = self.libraries.remove(name).ok_or_else(&unbound)?;
        let answered = library.handle_hook_hosted(
            hook,
            &symbol,
            id,
            crate::provider::HookHost {
                output: self.output,
                policy,
                console,
                filesystem,
            },
        );
        let fallback = if answered.is_none() {
            let value = Value::LibraryHandle {
                provider: bn_value::shared_string(provider),
                kind: bn_value::shared_string(kind),
                id,
            };
            match hook {
                HandleHook::Retain => library.retain(&value, span),
                HandleHook::Release => library.release(&value, span),
            }
        } else {
            None
        };
        self.libraries.insert(name, library);
        if let Some(result) = fallback {
            return result;
        }
        match answered {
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
