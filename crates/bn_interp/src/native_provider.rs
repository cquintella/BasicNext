// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A library provider that calls thunks generated from a binding descriptor.
//! The context is built for the call. A `STRUCT` is one pointer.

use std::collections::HashMap;
use std::io::Write;

use bn_abi::thunk::{Entry, FieldKind, ResultShape, Word};
use bn_diag::Diagnostic;
use bn_ir::binding::{
    AbiType, BindingTable, MemberBinding, NativeBinding, Receiver, ResultConvention,
};
use bn_rt::Policy;
use bn_source::Span;
use bn_value::Value;

use crate::LibraryCall;
use crate::provider::{CoreContext, HookHost, Provider};

mod dynamic;
mod marshal;
use dynamic::{EntryTarget, dynamic_entry};
use marshal::{
    CallFailure, error_value, finish, handle_argument, int_argument, library_call,
    marshal_with_pins,
};

/// Finds the thunk of one native symbol.
pub type ThunkLookup = fn(&str) -> Option<&'static Entry>;

/// The fields of one generated C struct, in declaration order.
pub type FieldLookup = fn(&str) -> Option<&'static [FieldKind]>;
/// The field layout of each `STRUCT` a library module exports, by name: how a
/// `STRUCT` argument crosses to a provider loaded as a shared object.
pub type StructLayouts = std::collections::HashMap<String, Vec<FieldKind>>;

/// One library served through thunks.
#[derive(Clone, Debug)]
pub struct NativeProvider(std::sync::Arc<NativeProviderInner>);

#[derive(Debug)]
pub struct NativeProviderInner {
    library: String,
    /// The archive the binding names: the owner of the host files it opens.
    owner: crate::LibraryOwner,
    members: HashMap<String, Member>,
    thunks_by_id: Vec<Option<Member>>,
    hooks: HashMap<String, &'static Entry>,
    await_entry: Option<EntryTarget>,
    fields: FieldLookup,
    pinned_regions: std::sync::Mutex<Vec<PinnedRegion>>,
}

impl std::ops::Deref for NativeProvider {
    type Target = NativeProviderInner;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A `POINTER TO T[]` region whose packed C buffer must stay at a stable
/// address across calls.
#[derive(Debug)]
struct PinnedRegion {
    handle: bn_runtime::Handle,
    layout: crate::native_vector::Layout,
    packed: crate::native_vector::NumericBuffer,
}

#[derive(Clone, Debug)]
struct Member {
    entry: EntryTarget,
    handle_class: String,
    /// The member is `<Class>.CONSTRUCTOR`: `NEW` calls it with the
    /// arguments ([`Provider::construct`]); the later call does nothing.
    constructor: bool,
    /// Whether any parameter crosses as a vector or writable region.
    has_regions: bool,
    /// The run-time errors a `stop` member may stop with; empty otherwise.
    stops: Vec<bn_diag::DiagId>,
    /// A failed status stops the program at the call: the result has no
    /// `Error` alternative (`ResultConvention::failure_stops`).
    failure_stops: bool,
    /// How a stop names the member: `Lib.Member`.
    name: String,
}

/// The host of one call: where the context writes and which policy it carries.
pub struct CallHost<'a> {
    /// The program's standard output.
    pub output: &'a mut dyn Write,
    /// The program's ARC core for library object handles.
    pub arc: Option<&'a mut bn_rt::arc::ArcCore>,
    /// The policy ceiling of this call.
    pub policy: Policy,
    /// The program's table of files the library holds open.
    pub files: crate::LibraryFiles,
}

impl std::fmt::Debug for CallHost<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("CallHost").finish_non_exhaustive()
    }
}

pub(crate) type CallbackHost<'a> = (
    &'a bn_ir::ValidatedModule,
    &'a crate::HostEnv,
    crate::task_output::TaskOutput,
);

impl NativeProvider {
    /// Checks every native and handle symbol against `thunks`.
    ///
    /// # Errors
    ///
    /// Returns `BINDING_INVALID` when a symbol has no thunk, or the thunk's
    /// parameter list differs from the record.
    pub fn load(
        library: &str,
        path: &str,
        table: &BindingTable,
        thunks: ThunkLookup,
        fields: FieldLookup,
    ) -> Result<Self, Diagnostic> {
        let mut members = HashMap::new();
        let mut thunks_by_id = Vec::with_capacity(table.members.len());
        let hooks = HashMap::new();
        for (name, binding) in &table.members {
            let MemberBinding::Native(native) = binding else {
                thunks_by_id.push(None);
                continue;
            };
            let entry = EntryTarget::Static(ready(path, native, thunks, fields)?);
            let handle_class = class_of(library, name);
            let constructor = *name == bn_ir::names::constructor_name(&handle_class);
            let has_regions = entry
                .parameters()
                .iter()
                .any(|word| matches!(word, Word::Vector(_) | Word::Region(_)));
            let member = Member {
                entry,
                handle_class,
                constructor,
                has_regions,
                stops: native.stops.clone(),
                failure_stops: native.result.failure_stops(),
                name: bn_diag::library_stop::member_name(library, name),
            };
            members.insert(name.clone(), member.clone());
            thunks_by_id.push(Some(member));
        }
        let await_entry = table
            .task_symbols()
            .and_then(|symbols| (thunks)(&symbols.wait))
            .map(EntryTarget::Static);
        Ok(Self(std::sync::Arc::new(NativeProviderInner {
            library: library.to_owned(),
            owner: table.archive.as_bytes().into(),
            members,
            thunks_by_id,
            hooks,
            await_entry,
            fields,
            pinned_regions: std::sync::Mutex::new(Vec::new()),
        })))
    }

    /// Builds a provider backed by a verified shared object loaded through
    /// [`bn_native_loader`].
    ///
    /// # Errors
    ///
    /// Returns `BINDING_INVALID` when a native member symbol or shape cannot be
    /// bound to the loaded shared object.
    pub fn load_dynamic(
        library: &str,
        path: &str,
        table: &BindingTable,
        loaded: &bn_native_loader::LoadedProvider,
        structs: &StructLayouts,
    ) -> Result<Self, Diagnostic> {
        fn no_fields(_: &str) -> Option<&'static [FieldKind]> {
            None
        }
        let mut members = HashMap::new();
        let mut thunks_by_id = Vec::with_capacity(table.members.len());
        for (name, binding) in &table.members {
            let MemberBinding::Native(native) = binding else {
                thunks_by_id.push(None);
                continue;
            };
            let entry = dynamic_entry(native, loaded, structs, native.declared_result.clone())
                .ok_or_else(|| shape(path, &native.symbol))?;
            let handle_class = class_of(library, name);
            let constructor = *name == bn_ir::names::constructor_name(&handle_class);
            let has_regions = entry
                .parameters()
                .iter()
                .any(|word| matches!(word, Word::Vector(_) | Word::Region(_)));
            let member = Member {
                entry,
                handle_class,
                constructor,
                has_regions,
                stops: native.stops.clone(),
                failure_stops: native.result.failure_stops(),
                name: bn_diag::library_stop::member_name(library, name),
            };
            members.insert(name.clone(), member.clone());
            thunks_by_id.push(Some(member));
        }
        let await_entry = table.task_symbols().and_then(|symbols| {
            loaded
                .symbol(&symbols.wait)
                .map(|ptr| EntryTarget::Dynamic {
                    symbol: symbols.wait,
                    ptr,
                    parameters: vec![Word::Handle, Word::Int64],
                    spreads: vec![None, None],
                    result: ResultShape::CallbackValue,
                    declared: String::new(),
                })
        });
        Ok(Self(std::sync::Arc::new(NativeProviderInner {
            library: library.to_owned(),
            owner: table.archive.as_bytes().into(),
            members,
            thunks_by_id,
            hooks: HashMap::new(),
            await_entry,
            fields: no_fields,
            pinned_regions: std::sync::Mutex::new(Vec::new()),
        })))
    }

    /// Marshals `arguments`, builds the context, and calls the member's thunk.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the member or an argument cannot be marshalled.
    /// A failing thunk is `Ok` of `Value::Error` carrying that call's report.
    pub fn invoke(
        &self,
        host: CallHost<'_>,
        member: &str,
        arguments: &[Value],
    ) -> Result<Value, Diagnostic> {
        self.invoke_indexed(host, None, member, arguments)
    }

    /// Directly calls the member by static index or fallback name.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the member or an argument cannot be marshalled.
    pub fn invoke_indexed(
        &self,
        host: CallHost<'_>,
        member_id: Option<u16>,
        member: &str,
        arguments: &[Value],
    ) -> Result<Value, Diagnostic> {
        // A host calling a library outside a program has no source location.
        let span = Span::unknown();
        let ready = self.find(member_id, member, span)?;
        if ready.constructor {
            return Ok(Value::Null);
        }
        self.call_member(host, ready, arguments, span)
            .map_err(|failure| failure.diagnose(ready, None, span))
            .map(|(value, _written)| value)
    }

    fn find(
        &self,
        member_id: Option<u16>,
        member: &str,
        span: Span,
    ) -> Result<&Member, Diagnostic> {
        let direct = member_id
            .and_then(|id| self.thunks_by_id.get(id as usize))
            .and_then(Option::as_ref);
        direct
            .or_else(|| self.members.get(member))
            .ok_or_else(|| crate::runtime_error(bn_diag::DiagId::FUNCTION_NOT_FOUND, member, span))
    }

    /// Calls `ready` and returns its value and, in parameter order, what the
    /// library left in each writable region.
    fn call_member(
        &self,
        host: CallHost<'_>,
        ready: &Member,
        arguments: &[Value],
        span: Span,
    ) -> Result<(Value, Vec<Vec<Value>>), CallFailure> {
        self.call_member_with_pins(host, ready, arguments, &[], None, span)
    }

    fn call_member_with_pins(
        &self,
        host: CallHost<'_>,
        ready: &Member,
        arguments: &[Value],
        pinned_args: &[(usize, bn_abi::thunk::VectorArgument)],
        callback_host: Option<&CallbackHost<'_>>,
        span: Span,
    ) -> Result<(Value, Vec<Vec<Value>>), CallFailure> {
        let marshalled = marshal_with_pins(
            &ready.entry,
            arguments,
            self.fields,
            pinned_args,
            callback_host,
            span,
        )?;
        let mut frame = LibraryCall::with_lazy_clock(host.output, host.policy, host.files);
        frame.set_owner(std::sync::Arc::clone(&self.owner));
        if let Some(arc) = host.arc {
            frame.set_arc(arc);
        }
        frame.set_borrowed_regions(
            pinned_args
                .iter()
                .filter_map(|(index, _)| match arguments.get(*index) {
                    Some(Value::Pointer { handle, .. }) => Some((
                        *index,
                        bn_rt::arc::ObjectId::from_parts(handle.slot, handle.generation),
                    )),
                    _ => None,
                })
                .collect(),
        );
        let outcome = frame.with_context(|ctx| ready.entry.call(ctx, &marshalled.arguments));
        let report = frame.report_texts();
        let written = marshalled.written_regions();
        finish(outcome, &report, &self.library, ready, span).map(|value| (value, written))
    }

    fn refresh_pinned_regions(
        &self,
        memory: &bn_runtime::Heap<Value>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let mut pinned_regions = self
            .pinned_regions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for pinned in &mut *pinned_regions {
            pinned
                .packed
                .refresh_from(pinned.layout, memory, pinned.handle, span)?;
        }
        Ok(())
    }

    fn flush_pinned_regions(
        &self,
        memory: &mut bn_runtime::Heap<Value>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let pinned_regions = self
            .pinned_regions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for pinned in &*pinned_regions {
            if memory.len(pinned.handle, span).is_ok() {
                pinned.packed.write_to(memory, pinned.handle, span)?;
            }
        }
        Ok(())
    }

    fn pin_constructor_regions(
        &self,
        words: &[Word],
        arguments: &[Value],
        memory: &bn_runtime::Heap<Value>,
        span: Span,
    ) -> Result<Vec<(usize, bn_abi::thunk::VectorArgument)>, Diagnostic> {
        let mut pinned_regions = self
            .pinned_regions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pinned_args = Vec::new();
        for (index, (word, value)) in words.iter().zip(arguments.iter()).enumerate() {
            let Word::Region(element) = word else {
                continue;
            };
            let Value::Pointer { handle, .. } = value else {
                return Err(crate::type_mismatch(
                    element,
                    "non-pointer",
                    library_call(),
                    span,
                ));
            };
            let Some(layout) = crate::native_vector::Layout::of(element) else {
                return Err(crate::type_mismatch(
                    element,
                    bn_catalog::text("modules", "msg.unknown_element"),
                    library_call(),
                    span,
                ));
            };
            let existing = pinned_regions
                .iter()
                .position(|entry| entry.handle == *handle && entry.layout == layout);
            let slot = if let Some(pos) = existing {
                pinned_regions[pos]
                    .packed
                    .refresh_from(layout, memory, *handle, span)?;
                pos
            } else {
                let len = memory.len(*handle, span)?;
                let mut items = Vec::with_capacity(len);
                for i in 0..len {
                    items.push(memory.get(*handle, i, span)?.clone());
                }
                let packed = crate::native_vector::NumericBuffer::pack(layout, &items, span)?;
                pinned_regions.push(PinnedRegion {
                    handle: *handle,
                    layout,
                    packed,
                });
                pinned_regions.len() - 1
            };
            let arg = pinned_regions[slot].packed.argument(layout, span)?;
            pinned_args.push((index, arg));
        }
        Ok(pinned_args)
    }

    /// Calls `ready` for a program: a writable region is read from the
    /// program's memory before the call and written back after it, as a
    /// compiled program's library writes into the region itself.
    fn call_in_core(
        &self,
        core: &mut dyn CoreContext,
        ready: &Member,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_with_regions(core, ready, arguments, span)
            .map_err(|failure| failure.diagnose(ready, core.called_member().as_deref(), span))
    }

    fn call_with_regions(
        &self,
        core: &mut dyn CoreContext,
        ready: &Member,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, CallFailure> {
        self.refresh_pinned_regions(core.memory(), span)?;
        let policy = core.policy().clone();
        let files = core.host().library_files();
        let has_callbacks = ready
            .entry
            .parameters()
            .iter()
            .any(|word| matches!(word, Word::Callback));
        let callback_env = has_callbacks.then(|| {
            (
                core.module().clone(),
                core.host().fork_for_task(),
                core.register_callback_output(),
            )
        });
        let callback_host = callback_env
            .as_ref()
            .map(|(module, host, sink)| (module, host, sink.clone()));
        let pins = ready.has_regions
            && ready.constructor
            && matches!(
                ready.entry.result(),
                ResultShape::Handle | ResultShape::HandleOrError
            );
        let value = if pins || !ready.has_regions {
            let pinned_args = if pins {
                self.pin_constructor_regions(
                    ready.entry.parameters(),
                    arguments,
                    core.memory(),
                    span,
                )?
            } else {
                Vec::new()
            };
            let (output, arc) = core.output_and_arc();
            let (value, _) = self.call_member_with_pins(
                CallHost {
                    output,
                    arc: Some(arc),
                    policy,
                    files: std::sync::Arc::clone(&files),
                },
                ready,
                arguments,
                &pinned_args,
                callback_host.as_ref(),
                span,
            )?;
            value
        } else {
            let (prepared, regions) = crate::native_vector::read_regions(
                ready.entry.parameters(),
                arguments,
                core.memory(),
                span,
            )?;
            let (output, arc) = core.output_and_arc();
            let (value, written) = self.call_member_with_pins(
                CallHost {
                    output,
                    arc: Some(arc),
                    policy,
                    files: std::sync::Arc::clone(&files),
                },
                ready,
                &prepared,
                &[],
                callback_host.as_ref(),
                span,
            )?;
            crate::native_vector::write_regions(core.memory_mut(), &regions, written, span)?;
            value
        };
        self.flush_pinned_regions(core.memory_mut(), span)?;
        core.forward_callback_output();
        Ok(value)
    }
    /// Statelessly invokes a member by optional index or name (`&self`).
    ///
    /// # Errors
    ///
    /// Returns the runtime diagnostic the call produces.
    pub fn call_slice_shared(
        &self,
        core: &mut dyn CoreContext,
        member_id: Option<u16>,
        member: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let ready = self.find(member_id, member, span)?.clone();
        if ready.constructor {
            return Ok(Value::Null);
        }
        self.call_in_core(core, &ready, arguments, span)
    }

    /// Statelessly constructs a library class (`&self`).
    pub fn construct_shared(
        &self,
        core: &mut dyn CoreContext,
        class: &str,
        arguments: &[Value],
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let class = class.rsplit('.').next().unwrap_or(class);
        let ready = self
            .members
            .get(&bn_ir::names::constructor_name(class))?
            .clone();
        Some(self.call_in_core(core, &ready, arguments, span))
    }

    /// Statelessly runs a cached handle retain/release hook (`&self`).
    #[must_use]
    pub fn handle_hook_hosted_shared(
        &self,
        symbol: &str,
        id: u64,
        host: HookHost<'_>,
    ) -> Option<bool> {
        let entry = *self.hooks.get(symbol)?;
        let mut frame = LibraryCall::with_lazy_clock(host.output, host.policy, host.files);
        frame.set_owner(std::sync::Arc::clone(&self.owner));
        let outcome =
            frame.with_context(|ctx| entry.call(ctx, &[bn_abi::thunk::Argument::Handle(id)]));
        Some(outcome.is_ok())
    }

    /// Statelessly submits an asynchronous task (`&self`).
    pub fn call_async_shared(
        &self,
        core: &mut dyn CoreContext,
        queue: &Value,
        task: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let ready = self.members.get(bn_ir::binding::TASK_SUBMIT_MEMBER)?;
        if !ready
            .entry
            .parameters()
            .iter()
            .any(|word| matches!(word, Word::Callback))
        {
            return None;
        }
        let queue_id = match handle_argument(queue, span) {
            Ok(bn_abi::thunk::Argument::Handle(id)) => id,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let output_sink = core.register_async_output();
        let origin = core.async_library_origin(task, span);
        let (module, host) = (core.module().clone(), core.host().fork_for_task());
        let callback = crate::library_call::build_async_callback(
            module,
            task.to_owned(),
            arguments,
            core.output_and_arc().1,
            host,
            Some(output_sink),
            origin,
        );
        let policy = core.policy().clone();
        let files = core.host().library_files();
        let (output, arc) = core.output_and_arc();
        let mut frame = LibraryCall::with_lazy_clock(output, policy, files);
        frame.set_owner(std::sync::Arc::clone(&self.owner));
        frame.set_arc(arc);
        let outcome = frame.with_context(|ctx| {
            ready.entry.call(
                ctx,
                &[
                    bn_abi::thunk::Argument::Handle(queue_id),
                    bn_abi::thunk::Argument::Callback(callback),
                ],
            )
        });
        let report = frame.report_texts();
        drop(frame);
        Some(
            finish(outcome, &report, &self.library, ready, span)
                .map_err(|failure| failure.diagnose(ready, core.called_member().as_deref(), span)),
        )
    }

    /// Statelessly awaits an asynchronous task (`&self`).
    pub fn call_await_shared(
        &self,
        core: &mut dyn CoreContext,
        ticket: &Value,
        timeout: &Value,
        ty: &bn_types::Type,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        let await_entry = self.await_entry.as_ref()?;
        let ticket_id = match handle_argument(ticket, span) {
            Ok(bn_abi::thunk::Argument::Handle(id)) => id,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let timeout_ms = match int_argument(timeout, span) {
            Ok(bn_abi::thunk::Argument::Int64(ms)) => ms,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let policy = core.policy().clone();
        let files = core.host().library_files();
        let (output, arc) = core.output_and_arc();
        let mut frame = LibraryCall::with_lazy_clock(output, policy, files);
        frame.set_owner(std::sync::Arc::clone(&self.owner));
        frame.set_arc(arc);
        let outcome = frame.with_context(|ctx| {
            await_entry.call(
                ctx,
                &[
                    bn_abi::thunk::Argument::Handle(ticket_id),
                    bn_abi::thunk::Argument::Int64(timeout_ms),
                ],
            )
        });
        let report = frame.report_texts();
        let value = match outcome {
            Ok(bn_abi::thunk::Value::CallbackResult { kind, bits, ptr }) => {
                // Unpacked first: it takes over the `STRING` the library gave.
                let raw = crate::library_call::unpack_callback_result(kind, bits, ptr);
                let expected = bn_types::task_result::expected_tag(ty);
                if expected == bn_types::task_result::DISCARD || kind as i32 == expected {
                    coerce_await_result(raw, ty)
                } else {
                    await_type_error()
                }
            }
            Ok(_) => Value::Null,
            Err(_) => error_value(&self.library, &report),
        };
        Some(Ok(value))
    }
}

impl Provider for NativeProvider {
    fn as_native(&self) -> Option<NativeProvider> {
        Some(self.clone())
    }

    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_slice_shared(core, None, member, &arguments, span)
    }

    fn call_slice(
        &mut self,
        core: &mut dyn CoreContext,
        member_id: Option<u16>,
        member: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call_slice_shared(core, member_id, member, arguments, span)
    }

    fn construct(
        &mut self,
        core: &mut dyn CoreContext,
        class: &str,
        arguments: &[Value],
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        self.construct_shared(core, class, arguments, span)
    }

    fn handle_hook_hosted(
        &mut self,
        _hook: crate::provider::HandleHook,
        symbol: &str,
        id: u64,
        host: HookHost<'_>,
    ) -> Option<bool> {
        self.handle_hook_hosted_shared(symbol, id, host)
    }

    fn call_async(
        &mut self,
        core: &mut dyn CoreContext,
        queue: &Value,
        task: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        self.call_async_shared(core, queue, task, arguments, span)
    }

    fn call_await(
        &mut self,
        core: &mut dyn CoreContext,
        ticket: &Value,
        timeout: &Value,
        ty: &bn_types::Type,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        self.call_await_shared(core, ticket, timeout, ty, span)
    }
}

/// The `Error` of an `AWAIT` into a type that is not the task's (`0.7.md`,
/// "Result type `T`"), as `bn_rt_await_result_check` records it for `bnc`.
fn await_type_error() -> Value {
    let [message, cause] = bn_rt::task_abi::await_type_texts();
    Value::domain_error(
        bn_types::error_codes::TASK_DOMAIN,
        bn_rt::task_abi::STATUS_INVALID_ARGUMENT,
        bn_rt::task_abi::OPERATION_AWAIT,
        message,
        cause,
    )
}

pub(crate) fn coerce_await_result(value: Value, expected: &bn_types::Type) -> Value {
    let target = match expected {
        bn_types::Type::Alternative(items) => items
            .iter()
            .find(|item| !matches!(item, bn_types::Type::Named(name) if name == "Error"))
            .unwrap_or(expected),
        other => other,
    };
    match (value, target) {
        (Value::Integer(n, _), bn_types::Type::Integer(kind)) => Value::Integer(n, *kind),
        (Value::Integer(n, _), bn_types::Type::Named(name)) if name == "DATE" => {
            Value::Date(i32::try_from(n).unwrap_or(0))
        }
        (Value::Integer(n, _), bn_types::Type::Named(name)) if name == "TIME" => {
            Value::Time(u32::try_from(n).unwrap_or(0))
        }
        (Value::Float(f, _), bn_types::Type::Float(kind)) => Value::Float(f, *kind),
        (other, _) => other,
    }
}

fn ready(
    path: &str,
    native: &NativeBinding,
    thunks: ThunkLookup,
    fields: FieldLookup,
) -> Result<&'static Entry, Diagnostic> {
    let Some(entry) = thunks(&native.symbol) else {
        return Err(missing(path, &native.symbol));
    };
    let declared = declared(native);
    let words_match = entry.parameters().len() == declared.len()
        && entry
            .parameters()
            .iter()
            .zip(declared.iter().copied())
            .all(|(word, abi)| word_matches(word, abi, fields));
    if entry.context_first() && words_match && result_shape(native.result) == Some(entry.result()) {
        Ok(entry)
    } else {
        Err(shape(path, &native.symbol))
    }
}

fn declared(native: &NativeBinding) -> Vec<AbiType> {
    let mut types = Vec::new();
    if native.receiver == Receiver::Instance {
        types.push(AbiType::Handle);
    }
    types.extend(native.parameters.iter().copied());
    types
}

/// The thunk shape that serves `result`; `None` for a convention no thunk
/// serves, so the record is refused when the library loads.
fn result_shape(result: ResultConvention) -> Option<ResultShape> {
    // A member whose failures stop crosses as the convention carrying a
    // status; only the reading of a failure differs.
    let result = result.crossing();
    Some(match result {
        ResultConvention::Void => ResultShape::Void,
        ResultConvention::VoidOrError => ResultShape::VoidOrError,
        ResultConvention::Value(AbiType::Int32) => ResultShape::Int32,
        ResultConvention::Value(AbiType::Int64) => ResultShape::Int64,
        ResultConvention::Value(AbiType::Float64) => ResultShape::Float64,
        ResultConvention::Value(AbiType::Boolean) => ResultShape::Boolean,
        ResultConvention::Value(AbiType::String) => ResultShape::String,
        ResultConvention::Value(AbiType::Address) => ResultShape::Address,
        ResultConvention::Value(AbiType::Handle) => ResultShape::Handle,
        ResultConvention::ValueOrError(AbiType::String) => ResultShape::StringOrError,
        ResultConvention::ValueOrError(AbiType::Address) => ResultShape::AddressOrError,
        ResultConvention::ValueOrError(AbiType::Handle) => ResultShape::HandleOrError,
        ResultConvention::ValueOrError(AbiType::Int64) => ResultShape::Int64OrError,
        ResultConvention::ValueOrError(AbiType::Float64) => ResultShape::Float64OrError,
        ResultConvention::ValueOrError(AbiType::Boolean) => ResultShape::BooleanOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Int64) => ResultShape::Int64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Float64) => ResultShape::Float64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::String) => ResultShape::StringOrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Boolean) => ResultShape::BooleanOrNaOrError,
        ResultConvention::ErrorOrNa => ResultShape::ErrorOrNa,
        ResultConvention::Value(_)
        | ResultConvention::ValueOrError(_)
        | ResultConvention::ValueOrNa(_)
        | ResultConvention::ValueOrNaOrError(_)
        | ResultConvention::ValueOrStop(_)
        | ResultConvention::VoidOrStop => return None,
    })
}

fn word_matches(word: &Word, abi: AbiType, fields: FieldLookup) -> bool {
    match (word, abi) {
        (Word::Int32, AbiType::Int32)
        | (Word::Int64, AbiType::Int64)
        | (Word::Float64, AbiType::Float64)
        | (Word::Boolean, AbiType::Boolean)
        | (Word::String, AbiType::String)
        | (Word::Endpoint, AbiType::Endpoint)
        | (Word::Cidr, AbiType::Cidr)
        | (Word::Address, AbiType::Address)
        | (Word::Handle, AbiType::Handle)
        | (Word::Callback, AbiType::Callback) => true,
        (Word::Struct(name), AbiType::Struct) => fields(name).is_some(),
        (Word::Vector(element), AbiType::Vector) => {
            crate::native_vector::Layout::of(element).is_some()
        }
        (Word::Region(element), AbiType::Region | AbiType::Vector) => {
            crate::native_vector::Layout::of(element)
                .is_some_and(crate::native_vector::Layout::is_number)
        }
        _ => false,
    }
}

fn class_of(library: &str, member: &str) -> String {
    member
        .split_once('.')
        .map_or_else(|| library.to_owned(), |(class, _rest)| class.to_owned())
}

fn missing(path: &str, symbol: &str) -> Diagnostic {
    invalid(
        path,
        bn_catalog::fill(
            "modules",
            "binding.error.missing_thunk",
            &[("symbol", &symbol)],
        ),
    )
}

fn shape(path: &str, symbol: &str) -> Diagnostic {
    invalid(
        path,
        bn_catalog::fill(
            "modules",
            "binding.error.thunk_shape",
            &[("symbol", &symbol)],
        ),
    )
}

fn invalid(path: &str, detail: String) -> Diagnostic {
    let span = Span::unknown();
    match Diagnostic::structured(
        bn_diag::DiagId::BINDING_INVALID,
        vec![
            ("path".into(), path.into()),
            ("detail".into(), detail.into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    ) {
        Ok(diagnostic) => diagnostic,
        Err(text) => Diagnostic {
            code: bn_diag::DiagId::BINDING_INVALID.code(),
            message: text.into(),
            span,
            structured: None,
        },
    }
}

/// Builds a native provider from a pre-resolved [`BindingTable`] and thunk
/// table, or a provider that reports `LIBRARY_PROVIDER_UNAVAILABLE` on the
/// first call when a thunk fails to load.
#[must_use]
pub fn native_library_table(
    name: &'static str,
    path: &'static str,
    table: &BindingTable,
    thunks: ThunkLookup,
    fields: FieldLookup,
) -> Box<dyn Provider> {
    match NativeProvider::load(name, path, table, thunks, fields) {
        Ok(provider) => Box::new(provider),
        Err(_) => Box::new(Unloaded { name }),
    }
}

/// Builds a native provider from its binding descriptor and thunk table, or a
/// provider that reports `LIBRARY_PROVIDER_UNAVAILABLE` on the first call when
/// the descriptor or a thunk fails to load.
#[must_use]
pub fn native_library(
    name: &'static str,
    path: &'static str,
    descriptor: &'static str,
    thunks: ThunkLookup,
    fields: FieldLookup,
) -> Box<dyn Provider> {
    let Ok(table) = BindingTable::parse(descriptor) else {
        return Box::new(Unloaded { name });
    };
    native_library_table(name, path, &table, thunks, fields)
}

struct Unloaded {
    name: &'static str,
}

impl Provider for Unloaded {
    fn call(
        &mut self,
        _core: &mut dyn CoreContext,
        _member: &str,
        _arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let name = self.name;
        Err(crate::runtime_error(
            bn_diag::DiagId::LIBRARY_PROVIDER_UNAVAILABLE,
            bn_catalog::fill("modules", "msg.provider_unavailable", &[("name", &name)]),
            span,
        ))
    }
}
