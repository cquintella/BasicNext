#![allow(
    clippy::wildcard_imports,
    clippy::too_many_lines,
    clippy::needless_return,
    clippy::ignored_unit_patterns,
    clippy::redundant_closure
)]
use super::*;

/// The context a missing callee names.
const FUNCTION_DISPATCH: &str = "function dispatch";

impl<'a> Executor<'a, '_> {
    pub(crate) fn call_named_from_slots(
        &mut self,
        name: &str,
        arg_ids: &[ValueId],
        values: &ValueSlots,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        const STACK_ARGS: usize = 16;
        let callees = std::rc::Rc::clone(self.callees());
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
        self.call_named_resolved(name, arguments, span, &callees, resolved)
    }

    pub(crate) fn call_named(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let callees = std::rc::Rc::clone(self.callees());
        let resolved = callees.callee(name);
        self.call_named_resolved(name, arguments, span, &callees, resolved)
    }

    /// `call_named` with the callee of `name` already looked up in `callees`.
    fn call_named_resolved(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
        callees: &std::rc::Rc<bn_ir::callee::CalleeTable>,
        resolved: Option<&bn_ir::callee::Callee>,
    ) -> Result<Value, Diagnostic> {
        // The language intrinsics first: a counted FOR calls two of them on
        // every iteration, and none has a dot, a `HOST.` or `#` prefix, or a
        // temporal name, so no later test would claim them.
        if name == bn_ir::names::STOPPING {
            let code = self.stop_code.take();
            self.unwinding = code;
            return Ok(Value::Boolean(code.is_some()));
        }
        if name == bn_ir::names::STOP_CODE {
            let code = self.unwinding.take().unwrap_or(0);
            return Ok(Value::Integer(code, IntegerType::Int32));
        }
        if matches!(name, "ASC" | "CHAR" | "TOLOWER" | "TOUPPER")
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
            Some(bn_ir::callee::Callee::Virtual { method }) => self
                .receiver_method(callees, method, &arguments)
                .ok_or_else(not_found)?
                .index(),
            _ => {
                return Err(not_found());
            }
        };
        let callee = self.module.functions.get(index).ok_or_else(not_found)?;
        if self.stack_base.abs_diff(super::super::stack_address()) > self.stack_budget {
            return Err(super::super::stack_overflow(callee.name.clone(), span));
        }
        let pinned = lifecycle_dispatch(callee, &arguments);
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
        let enters_library = !self.in_library_body && callee_in_library;
        let returns_to_program = self.in_library_body && !callee_in_library;
        if enters_library || returns_to_program {
            self.in_library_body = enters_library;
        }
        let mut result = self.function(&self.module.functions[index], arguments);
        if returns_to_program {
            self.in_library_body = true;
            if result.is_err() {
                self.stop_in_program = true;
            }
        }
        if enters_library {
            self.in_library_body = false;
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

    pub(crate) fn call_library_slice(
        &mut self,
        library: &str,
        member_id: Option<u16>,
        member: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let Some(native) = self.libraries.get(library).and_then(|p| p.as_native()) {
            return native.call_slice_shared(self, member_id, member, arguments, span);
        }
        // Take the provider out so it can borrow the core mutably during the call.
        let Some((key, mut provider)) = self.libraries.remove_entry(library) else {
            return Err(runtime_error(
                bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
                format!("{library} provider unavailable"),
                span,
            ));
        };
        let result = provider.call_slice(self, member_id, member, arguments, span);
        self.libraries.insert(key, provider);
        result
    }

    pub(crate) fn call_library(
        &mut self,
        library: &str,
        member: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_library_slice(library, None, member, arguments, span)
    }

    pub(crate) fn drain_async_outputs(&mut self) {
        for sink in &self.async_outputs {
            let mut buffer = sink
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !buffer.is_empty() {
                let _ = self.output.write_all(&buffer);
                buffer.clear();
            }
        }
    }

    pub(crate) fn call_core_async(
        &mut self,
        task: &str,
        arguments: Vec<Value>,
        _span: Span,
    ) -> Value {
        let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        self.async_outputs.push(std::sync::Arc::clone(&sink));
        let callback = crate::library_call::build_async_callback(
            self.module.clone(),
            task.to_owned(),
            arguments,
            self.host.fork_for_task(),
            Some(sink),
        );
        let policy = self.host.policy().clone();
        let console = self.module.console_import.is_some();
        let filesystem = self.module.filesystem_import.is_some();
        let mut out_handle = 0_u64;
        let (status, report) = {
            let mut frame = crate::library_call::LibraryCall::with_lazy_clock(
                self.output,
                policy,
                console,
                filesystem,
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
            Value::LibraryHandle {
                provider: std::sync::Arc::from(""),
                kind: std::sync::Arc::from("Task"),
                id: out_handle,
            }
        } else {
            crate::native_provider::error_value(&report, status)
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
        let policy = self.host.policy().clone();
        let console = self.module.console_import.is_some();
        let filesystem = self.module.filesystem_import.is_some();
        let mut result = bn_abi::callback::BnCallbackValue::null();
        let mut error = bn_abi::callback::BnCallbackError::empty();
        let (status, report) = {
            let mut frame = crate::library_call::LibraryCall::with_lazy_clock(
                self.output,
                policy,
                console,
                filesystem,
            );
            frame.set_arc(&mut self.arc);
            let status = frame.with_context(|ctx| {
                bn_rt::task_abi::bn_rt_core_async_await(
                    ctx,
                    ticket_id,
                    timeout_ms,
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
            Ok(crate::native_provider::error_value(&report, status))
        }
    }

    pub(crate) fn call_library_async(
        &mut self,
        callee_name: &str,
        queue: &Value,
        task: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let library = {
            let callees = std::rc::Rc::clone(self.callees());
            let Some(bn_ir::callee::Callee::Library { module, .. }) = callees.callee(callee_name)
            else {
                return None;
            };
            let program: &'a Module = self.module;
            program.standard_library_of(*module)?
        };
        if let Some(native) = self.libraries.get(library).and_then(|p| p.as_native()) {
            return native.call_async_shared(self, queue, task, arguments, span);
        }
        let (key, mut provider) = self.libraries.remove_entry(library)?;
        let result = provider.call_async(self, queue, task, arguments, span);
        self.libraries.insert(key, provider);
        result
    }

    pub(crate) fn call_library_await(
        &mut self,
        callee_name: &str,
        ticket: &Value,
        timeout: &Value,
        ty: &bn_types::Type,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let library = {
            let callees = std::rc::Rc::clone(self.callees());
            let Some(bn_ir::callee::Callee::Library { module, .. }) = callees.callee(callee_name)
            else {
                return None;
            };
            let program: &'a Module = self.module;
            program.standard_library_of(*module)?
        };
        if let Some(native) = self.libraries.get(library).and_then(|p| p.as_native()) {
            return native.call_await_shared(self, ticket, timeout, ty, span);
        }
        let (key, mut provider) = self.libraries.remove_entry(library)?;
        let result = provider.call_await(self, ticket, timeout, ty, span);
        self.libraries.insert(key, provider);
        result
    }

    /// `HOST.<capability>.<member>` served by a registered HOST provider.
    fn host_provider_call(
        &mut self,
        capability: &str,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Some((key, mut provider)) = self.hosts.remove_entry(capability) else {
            return Err(host_unavailable(capability, span));
        };
        let result = provider.call(self, member, arguments, span);
        self.hosts.insert(key, provider);
        result
    }

    /// `NEW <class>()` owned by a HOST capability (`FS.File`).
    pub(crate) fn host_allocate(
        &mut self,
        capability: &'static str,
        class: &str,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let Some(mut provider) = self.hosts.remove(capability) else {
            return Err(host_unavailable(capability, span));
        };
        let result = provider.allocate(class, span);
        self.hosts.insert(capability, provider);
        result.unwrap_or_else(|| Err(host_unavailable(capability, span)))
    }

    /// One more binding holds a handle owned by a HOST capability.
    pub(crate) fn host_retain(&mut self, value: &Value, span: Span) -> Result<(), Diagnostic> {
        let capabilities: Vec<&'static str> = self.hosts.keys().copied().collect();
        for capability in capabilities {
            let mut provider = self.hosts.remove(capability).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("frontend", "msg.key_just_listed"))
            });
            let result = provider.retain(value, span);
            self.hosts.insert(capability, provider);
            if let Some(result) = result {
                return result;
            }
        }
        Err(runtime_error(
            bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
            bn_catalog::text("frontend", "msg.no_host_capability_owns_this_handle"),
            span,
        ))
    }

    /// `RELEASE` of a handle owned by a HOST capability.
    pub(crate) fn host_release(&mut self, value: &Value, span: Span) -> Result<(), Diagnostic> {
        let capabilities: Vec<&'static str> = self.hosts.keys().copied().collect();
        for capability in capabilities {
            let mut provider = self.hosts.remove(capability).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("frontend", "msg.key_just_listed"))
            });
            let result = provider.release(value, span);
            self.hosts.insert(capability, provider);
            if let Some(result) = result {
                return result;
            }
        }
        Err(runtime_error(
            bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
            bn_catalog::text("frontend", "msg.no_host_capability_owns_this_handle"),
            span,
        ))
    }

    /// `NEW #N.Class()` served by a seam library, if `type_name` names one.
    pub(crate) fn allocate_from_library(
        &mut self,
        type_name: &str,
        arguments: &[Value],
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let (library, class) = self.library_type(type_name)?;
        if let Some(native) = self.libraries.get(library).and_then(|p| p.as_native()) {
            return native.construct_shared(self, class, arguments, span);
        }
        let (key, mut provider) = self.libraries.remove_entry(library)?;
        let result = provider.construct(self, class, arguments, span);
        self.libraries.insert(key, provider);
        result
    }

    /// `NEW <class>()` on a named seam library (cross-library use: one library
    /// creating a value of another for its own work).
    pub(crate) fn library_allocate_in(
        &mut self,
        library: &str,
        class: &str,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let (key, mut provider) = self.libraries.remove_entry(library)?;
        let result = provider.allocate(class, span);
        self.libraries.insert(key, provider);
        result
    }

    /// `RELEASE` of a handle owned by a seam library, if any claims it.
    pub(crate) fn release_from_library(
        &mut self,
        value: &Value,
        span: Span,
    ) -> Option<Result<(), Diagnostic>> {
        let libraries: Vec<&'static str> = self.libraries.keys().copied().collect();
        for library in libraries {
            let mut provider = self.libraries.remove(library).unwrap_or_else(|| {
                panic!("{}", bn_catalog::text("frontend", "msg.key_just_listed"))
            });
            let result = provider.release(value, span);
            self.libraries.insert(library, provider);
            if result.is_some() {
                return result;
            }
        }
        None
    }

    /// One more binding holds a handle owned by a seam library, if any claims it.
    pub(crate) fn library_retain(
        &mut self,
        value: &Value,
        span: Span,
    ) -> Option<Result<(), Diagnostic>> {
        let libraries: Vec<&'static str> = self.libraries.keys().copied().collect();
        for library in libraries {
            let Some(mut provider) = self.libraries.remove(library) else {
                continue;
            };
            let result = provider.retain(value, span);
            self.libraries.insert(library, provider);
            if result.is_some() {
                return result;
            }
        }
        None
    }

    /// Tells every library the core destroyed the object at `handle`.
    pub(crate) fn notify_object_destroyed(&mut self, handle: Handle) {
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each library forgets only its own handle: the order changes nothing"
        )]
        for provider in self.libraries.values_mut() {
            provider.object_destroyed(handle);
        }
    }
}

fn host_unavailable(capability: &str, span: Span) -> Diagnostic {
    runtime_error(
        bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
        format!("HOST.{capability} is not provided by this host"),
        span,
    )
}

impl crate::provider::CoreContext for Executor<'_, '_> {
    fn memory(&self) -> &Heap<Value> {
        &self.memory
    }

    fn memory_mut(&mut self) -> &mut Heap<Value> {
        &mut self.memory
    }

    fn call_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_named(name, arguments, span)
    }

    fn library_call(
        &mut self,
        library: &'static str,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_library(library, member, &arguments, span)
    }

    fn output(&mut self) -> &mut dyn std::io::Write {
        self.output
    }

    fn output_and_arc(&mut self) -> (&mut dyn std::io::Write, &mut bn_rt::arc::ArcCore) {
        (self.output, &mut self.arc)
    }

    fn module(&self) -> &Module {
        self.module
    }

    fn host(&self) -> &HostEnv {
        self.host
    }

    fn register_async_output(&mut self) -> std::sync::Arc<std::sync::Mutex<Vec<u8>>> {
        let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        self.async_outputs.push(std::sync::Arc::clone(&sink));
        sink
    }

    fn flush_async_outputs(&mut self) {
        self.drain_async_outputs();
    }

    fn allocate_object(&mut self, class: &str, span: Span) -> Result<Value, Diagnostic> {
        self.allocate_heap_object(class, span)
    }

    fn library_allocate(
        &mut self,
        library: &'static str,
        class: &str,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        self.library_allocate_in(library, class, span)
    }

    fn library_release(&mut self, value: &Value, span: Span) -> Option<Result<(), Diagnostic>> {
        self.release_from_library(value, span)
    }

    fn library_take(&mut self, library: &'static str) -> Option<Box<dyn provider::Provider>> {
        self.libraries.remove(library)
    }

    fn library_insert(&mut self, library: &'static str, provider: Box<dyn provider::Provider>) {
        self.libraries.insert(library, provider);
    }
}

/// Moves `diagnostic` and its labels to `span`, the program's call.
fn relocate(diagnostic: &mut Diagnostic, span: Span) {
    diagnostic.span = span;
    if let Some(structured) = &mut diagnostic.structured {
        for label in &mut structured.labels {
            label.span = span;
        }
    }
}
