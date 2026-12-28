//! Calls to named functions, the `ASYNC` and `AWAIT` core calls, and the lifecycle dispatch they apply.

#![allow(clippy::wildcard_imports)]
use super::dispatch::LibraryMethod;
use super::library_calls::relocate;
use super::*;
use crate::provider::CoreContext;

/// The context a missing callee names.
const FUNCTION_DISPATCH: &str = "function dispatch";

/// While a constructor, destructor or field initialiser of `function` runs on
/// its receiver, dispatch on that object is pinned to the declaring class; the
/// field initialisers of a subclass run as its base.
pub(super) fn lifecycle_dispatch(
    module: &bn_ir::Module,
    function: &bn_ir::Function,
    arguments: &[Value],
) -> Option<(Handle, String)> {
    use bn_ir::FunctionKind::{Constructor, Destructor, FieldInit};
    if !matches!(function.kind, Constructor | Destructor | FieldInit) {
        return None;
    }
    let Value::Object { handle, .. } = arguments.first()? else {
        return None;
    };
    let owner = function.owner.as_ref()?;
    let class = match function.kind {
        FieldInit => module.class_model.bases.get(owner).unwrap_or(owner),
        _ => owner,
    };
    Some((*handle, class.clone()))
}

impl<'a> Executor<'a, '_> {
    pub(crate) fn call_named_from_slots(
        &mut self,
        name: &str,
        arg_ids: &[ValueId],
        values: &ValueSlots,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        const STACK_ARGS: usize = 16;
        let callees = self.callees();
        // One lookup of `name` serves the library case here and the rest of
        // the dispatch in `call_named_resolved`.
        let resolved = callees.callee(name);
        if let Some(bn_ir::callee::Callee::Library {
            module,
            member,
            member_id,
            ..
        }) = resolved
        {
            let program: &'a Module = self.module;
            let Some(library) = program.standard_library_of(*module) else {
                return Err(super::super::name_not_found(name, FUNCTION_DISPATCH, span));
            };
            if arg_ids.len() <= STACK_ARGS {
                let mut stack = [const { Value::Null }; STACK_ARGS];
                for (slot, id) in stack.iter_mut().zip(arg_ids.iter()) {
                    *slot = value(values, *id, span)?.clone();
                }
                return self.call_library_slice(
                    library,
                    *member_id,
                    member,
                    &stack[..arg_ids.len()],
                    span,
                );
            }
            let args = arg_ids
                .iter()
                .map(|id| value(values, *id, span).cloned())
                .collect::<Result<Vec<_>, _>>()?;
            return self.call_library_slice(library, *member_id, member, &args, span);
        }
        let arguments = arg_ids
            .iter()
            .map(|id| value(values, *id, span).cloned())
            .collect::<Result<Vec<_>, _>>()?;
        self.call_named_resolved(name, arguments, span, callees, resolved)
    }

    pub(crate) fn call_named(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let callees = self.callees();
        let resolved = callees.callee(name);
        self.call_named_resolved(name, arguments, span, callees, resolved)
    }

    /// `call_named` with the callee of `name` already looked up in `callees`.
    fn call_named_resolved(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
        callees: &bn_ir::callee::CalleeTable,
        resolved: Option<&bn_ir::callee::Callee>,
    ) -> Result<Value, Diagnostic> {
        // The language intrinsics first: a counted FOR calls two of them on
        // every iteration, and none has a dot, a `HOST.` or `#` prefix, or a
        // temporal name, so no later test would claim them.
        if name == bn_ir::names::STOPPING {
            if let Some(code) = self.stop_code.take() {
                self.unwinding = Some(code);
                return Ok(Value::Boolean(true));
            }
            // A check during destructor cleanup must leave the outer STOP intact.
            return Ok(Value::Boolean(false));
        }
        if name == bn_ir::names::STOP_CODE {
            let code = self.stop_code.take().or(self.unwinding).unwrap_or(0);
            return Ok(Value::Integer(code, IntegerType::Int32));
        }
        if name == bn_ir::names::REQUIRE_LIVE {
            return match arguments.as_slice() {
                [Value::Boolean(true)] => Ok(Value::Null),
                [Value::Boolean(false)] => Err(runtime_error(
                    bn_diag::DiagId::USE_AFTER_RELEASE,
                    bn_catalog::text("frontend", "msg.value_consumed"),
                    span,
                )),
                _ => Err(runtime_error(
                    bn_diag::DiagId::INVALID_IR,
                    bn_catalog::text("frontend", "msg.require_live_signature"),
                    span,
                )),
            };
        }
        if matches!(name, "ASC" | "CHAR" | "VAL")
            || name == bn_ir::names::FOR_CONDITION
            || name == bn_ir::names::FOR_FITS
        {
            return builtin(name, &arguments, span);
        }
        if let Some(rest) = name.strip_prefix("HOST.") {
            if let Some((capability, member)) = rest.split_once('.')
                && self.hosts.contains_key(capability)
            {
                return self.host_provider_call(capability, member, arguments, span);
            }
            return Self::host_call(name, &arguments, span);
        }
        if let Some(member) = host_file_member(name) {
            // `<alias>.File.<method>` on a `Value::File` receiver.
            return self.host_provider_call("FileSystem", &member, arguments, span);
        }
        if is_temporal_builtin(name) {
            return temporal_call(name, &arguments, span);
        }
        let not_found = || super::super::name_not_found(name, FUNCTION_DISPATCH, span);
        let index = match resolved {
            // A standard module's members are supplied by its provider; the
            // data it declares (a STRUCT default, a STATIC initializer) is
            // lowered and resolves to a function instead.
            Some(bn_ir::callee::Callee::Library {
                module,
                member,
                member_id,
                ..
            }) => {
                let program: &'a Module = self.module;
                let Some(library) = program.standard_library_of(*module) else {
                    return Err(not_found());
                };
                return self.call_library_slice(library, *member_id, member, &arguments, span);
            }
            Some(bn_ir::callee::Callee::Super(id)) => id.index(),
            Some(bn_ir::callee::Callee::Function { id, method }) => {
                self.dispatch_index(callees, *id, method.as_deref(), &arguments)
            }
            Some(bn_ir::callee::Callee::Virtual { method }) => {
                if let Some(id) = self.receiver_method(callees, method, &arguments) {
                    id.index()
                } else if let Some(Value::LibraryHandle { class, .. }) = arguments.first() {
                    // A library handle reached through an interface: its
                    // class's member written in BN runs here, a native one
                    // goes to the provider, as a direct call would.
                    let provider = std::sync::Arc::clone(&class.provider);
                    let kind = std::sync::Arc::clone(&class.kind);
                    match self.library_handle_method(&provider, &kind, method) {
                        LibraryMethod::Body(index) => index,
                        LibraryMethod::Native(member_id) => {
                            let member = format!("{kind}.{method}");
                            return self.call_library_slice(
                                &provider, member_id, &member, &arguments, span,
                            );
                        }
                        LibraryMethod::Missing => return Err(not_found()),
                    }
                } else {
                    return Err(not_found());
                }
            }
            _ => {
                return Err(not_found());
            }
        };
        let callee = self.module.functions.get(index).ok_or_else(not_found)?;
        if self.stack_base.abs_diff(super::super::stack_address()) > self.stack_budget {
            return Err(super::super::stack_overflow(callee.name.clone(), span));
        }
        let pinned = lifecycle_dispatch(self.module, callee, &arguments);
        if let Some(pinned) = pinned.clone() {
            self.pinned_dispatch.push(pinned);
        }
        self.call_depth += 1;
        // A stop inside a library member written in BN is reported at the
        // program's call (error.md; BDFL decision, 2026-11-26): the outermost
        // call from program code into a library body takes the location.
        // A library body that calls program code back (a FUNCTION value) runs
        // program code again: a stop there keeps its own location, and the
        // library boundary it unwinds through does not move it.
        let callee_in_library = self.module.is_library_body(&self.module.functions[index]);
        let outer_call = self.library_call;
        let enters_library = outer_call.is_none() && callee_in_library;
        let returns_to_program = outer_call.is_some() && !callee_in_library;
        if enters_library || returns_to_program {
            self.library_call = enters_library.then_some((index, span));
        }
        let mut result = self.function(&self.module.functions[index], arguments);
        if enters_library || returns_to_program {
            self.library_call = outer_call;
        }
        if returns_to_program && result.is_err() {
            self.stop_in_program = true;
        }
        if enters_library {
            let located = std::mem::take(&mut self.stop_in_program);
            if let Err(diagnostic) = &mut result
                && !located
            {
                relocate(diagnostic, span);
            }
        }
        self.call_depth = self.call_depth.saturating_sub(1);
        if pinned.is_some() {
            let _ = self.pinned_dispatch.pop();
        }
        match result {
            Ok(Flow::Return(value)) => Ok(value.unwrap_or(Value::Null)),
            Ok(Flow::Stop(code)) => {
                self.stop_code = Some(code);
                Ok(Value::Null)
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn call_core_async(
        &mut self,
        task: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Value {
        let sink = self.async_output.clone();
        let callback = crate::library_call::build_async_callback(
            self.module.clone(),
            task.to_owned(),
            arguments,
            &self.arc,
            self.host.fork_for_task(),
            Some(sink),
            self.async_library_origin(task, span),
        );
        let policy = self.policy.clone();
        let mut out_handle = 0_u64;
        let (status, report) = {
            let mut frame = crate::library_call::LibraryCall::with_lazy_clock(
                self.output,
                policy,
                self.host.library_files(),
            );
            frame.set_arc(&mut self.arc);
            let status = frame.with_context(|ctx| {
                bn_rt::task_abi::bn_rt_core_async_submit(
                    ctx,
                    callback.task,
                    callback.context,
                    callback.drop_context,
                    callback.arguments,
                    callback.argument_count,
                    &raw mut out_handle,
                )
            });
            let report = frame.report_texts();
            (status, report)
        };
        if status == 0 && out_handle != 0 {
            Value::library_handle(
                std::sync::Arc::from(""),
                std::sync::Arc::from("Task"),
                out_handle,
            )
        } else {
            crate::library_call::core_task_error_value(&report, status)
        }
    }

    pub(crate) fn call_core_await(
        &mut self,
        ticket: &Value,
        timeout: &Value,
        ty: &bn_types::Type,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let ticket_id = match ticket {
            Value::LibraryHandle { id, .. } => *id,
            _ => {
                return Err(crate::runtime_error(
                    bn_diag::DiagId::TYPE_MISMATCH,
                    bn_catalog::text("frontend", "msg.await_requires_task"),
                    span,
                ));
            }
        };
        let timeout_ms = match timeout {
            Value::Integer(ms, _) => i64::try_from(*ms).unwrap_or(i64::MAX),
            _ => {
                return Err(crate::runtime_error(
                    bn_diag::DiagId::TYPE_MISMATCH,
                    bn_catalog::text("frontend", "msg.await_timeout_integer"),
                    span,
                ));
            }
        };
        let policy = self.policy.clone();
        let mut result = bn_abi::callback::BnCallbackValue::null();
        let mut error = bn_abi::callback::BnCallbackError::empty();
        let (status, report) = {
            let mut frame = crate::library_call::LibraryCall::with_lazy_clock(
                self.output,
                policy,
                self.host.library_files(),
            );
            frame.set_arc(&mut self.arc);
            let status = frame.with_context(|ctx| {
                bn_rt::task_abi::bn_rt_core_async_await_typed(
                    ctx,
                    ticket_id,
                    timeout_ms,
                    bn_types::task_result::expected_tag(ty),
                    &raw mut result,
                    &raw mut error,
                )
            });
            let report = frame.report_texts();
            (status, report)
        };
        if status == 0 {
            let raw = crate::library_call::unpack_callback_value(&result);
            Ok(crate::native_provider::coerce_await_result(raw, ty))
        } else {
            Ok(crate::library_call::core_task_error_value(&report, status))
        }
    }
}
