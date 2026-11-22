// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A library provider that calls thunks generated from a binding descriptor.
//! The context is built for the call. A `STRUCT` is one pointer.

use std::collections::HashMap;
use std::io::Write;

use bn_abi::thunk::{Argument, Entry, Failure, FieldKind, ResultShape, Word};
use bn_diag::Diagnostic;
use bn_ir::binding::{
    AbiType, BindingTable, MemberBinding, NativeBinding, Receiver, ResultConvention,
};
use bn_rt::Policy;
use bn_rt::string::{bn_rt_str_release, c_string_from_bytes, string_text};
use bn_source::{Position, Revision, SourceId, Span};
use bn_types::{FloatType, IntegerType};
use bn_value::{Value, shared_string};

use crate::LibraryCall;
use crate::library_call::ReportTexts;
use crate::provider::{CoreContext, HookHost, Provider};

/// Finds the thunk of one native symbol.
pub type ThunkLookup = fn(&str) -> Option<&'static Entry>;

/// The fields of one generated C struct, in declaration order.
pub type FieldLookup = fn(&str) -> Option<&'static [FieldKind]>;

/// The declared result types that cross as `int32_t` and are not integers.
const DATE_TYPE: &str = "DATE";
const TIME_TYPE: &str = "TIME";

fn library_call() -> &'static str {
    bn_catalog::text("modules", "op.library_call")
}

/// One library served through thunks.
#[derive(Clone, Debug)]
pub struct NativeProvider(std::sync::Arc<NativeProviderInner>);

#[derive(Debug)]
pub struct NativeProviderInner {
    library: String,
    members: HashMap<String, Member>,
    thunks_by_id: Vec<Option<Member>>,
    hooks: HashMap<String, &'static Entry>,
    thunks: ThunkLookup,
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
/// address across calls (for handle wrappers such as `BNFfi.*Array`).
#[derive(Debug)]
struct PinnedRegion {
    handle: bn_runtime::Handle,
    layout: crate::native_vector::Layout,
    packed: crate::native_vector::NumericBuffer,
}

#[derive(Clone, Debug)]
struct Member {
    entry: &'static Entry,
    handle_class: String,
    /// The member is `<Class>.CONSTRUCTOR`: `NEW` calls it with the
    /// arguments ([`Provider::construct`]); the later call does nothing.
    constructor: bool,
    /// Whether any parameter crosses as a vector or writable region.
    has_regions: bool,
    /// The run-time errors a `stop` member may stop with; empty otherwise.
    stops: Vec<bn_diag::DiagId>,
    /// How a stop names the member: `BNMath.ABS`.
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
    /// The program imported `HOST.Console`.
    pub console: bool,
    /// The program imported `HOST.FileSystem`.
    pub filesystem: bool,
}

impl std::fmt::Debug for CallHost<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CallHost")
            .field("console", &self.console)
            .field("filesystem", &self.filesystem)
            .finish_non_exhaustive()
    }
}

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
        let mut hooks = HashMap::new();
        for (name, binding) in &table.members {
            let MemberBinding::Native(native) = binding else {
                thunks_by_id.push(None);
                continue;
            };
            let entry = ready(path, native, thunks, fields)?;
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
                name: bn_diag::library_stop::member_name(library, name),
            };
            members.insert(name.clone(), member.clone());
            thunks_by_id.push(Some(member));
        }
        for recorded in table.handles.values() {
            let bn_ir::binding::HandleBinding::Hooks { retain, release } = recorded else {
                continue;
            };
            let retain_entry = hook(path, retain, thunks)?;
            let release_entry = hook(path, release, thunks)?;
            hooks.insert(retain.clone(), retain_entry);
            hooks.insert(release.clone(), release_entry);
        }
        Ok(Self(std::sync::Arc::new(NativeProviderInner {
            library: library.to_owned(),
            members,
            thunks_by_id,
            hooks,
            thunks,
            fields,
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
        let span = call_span();
        let ready = self.find(member_id, member, span)?;
        if ready.constructor {
            return Ok(Value::Null);
        }
        self.call_member(host, ready, arguments, span)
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
    ) -> Result<(Value, Vec<Vec<Value>>), Diagnostic> {
        self.call_member_with_pins(host, ready, arguments, &[], None, span)
    }

    fn call_member_with_pins(
        &self,
        host: CallHost<'_>,
        ready: &Member,
        arguments: &[Value],
        pinned_args: &[(usize, bn_abi::thunk::VectorArgument)],
        callback_host: Option<(&bn_ir::Module, &crate::HostEnv)>,
        span: Span,
    ) -> Result<(Value, Vec<Vec<Value>>), Diagnostic> {
        let marshalled = marshal_with_pins(
            ready.entry,
            arguments,
            self.fields,
            pinned_args,
            callback_host,
            span,
        )?;
        let mut frame =
            LibraryCall::with_lazy_clock(host.output, host.policy, host.console, host.filesystem);
        if let Some(arc) = host.arc {
            frame.set_arc(arc);
        }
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
                    "unknown element",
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
        self.refresh_pinned_regions(core.memory(), span)?;
        let policy = core.host().policy().clone();
        let console = core.module().console_import.is_some();
        let filesystem = core.module().filesystem_import.is_some();
        let has_callbacks = ready
            .entry
            .parameters()
            .iter()
            .any(|word| matches!(word, Word::Callback));
        let callback_env =
            has_callbacks.then(|| (core.module().clone(), core.host().fork_for_task()));
        let callback_host = callback_env.as_ref().map(|(module, host)| (module, host));
        let value = if ready.has_regions
            && ready.constructor
            && matches!(
                ready.entry.result(),
                ResultShape::Handle | ResultShape::HandleOrError
            ) {
            let pinned_args = self.pin_constructor_regions(
                ready.entry.parameters(),
                arguments,
                core.memory(),
                span,
            )?;
            let (output, arc) = core.output_and_arc();
            let (value, _) = self.call_member_with_pins(
                CallHost {
                    output,
                    arc: Some(arc),
                    policy,
                    console,
                    filesystem,
                },
                ready,
                arguments,
                &pinned_args,
                callback_host,
                span,
            )?;
            value
        } else if !ready.has_regions {
            let (output, arc) = core.output_and_arc();
            let (value, _) = self.call_member_with_pins(
                CallHost {
                    output,
                    arc: Some(arc),
                    policy,
                    console,
                    filesystem,
                },
                ready,
                arguments,
                &[],
                callback_host,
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
                    console,
                    filesystem,
                },
                ready,
                &prepared,
                &[],
                callback_host,
                span,
            )?;
            crate::native_vector::write_regions(core.memory_mut(), &regions, written, span)?;
            value
        };
        self.flush_pinned_regions(core.memory_mut(), span)?;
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
        let mut frame =
            LibraryCall::with_lazy_clock(host.output, host.policy, host.console, host.filesystem);
        let outcome = frame.with_context(|ctx| entry.call(ctx, &[Argument::Handle(id)]));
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
        let ready = self.members.get("Queue.Async")?;
        if !ready
            .entry
            .parameters()
            .iter()
            .any(|word| matches!(word, Word::Callback))
        {
            return None;
        }
        let queue_id = match handle_argument(queue, span) {
            Ok(Argument::Handle(id)) => id,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let callback = crate::library_call::build_async_callback(
            core.module().clone(),
            task.to_owned(),
            arguments,
            core.host().fork_for_task(),
        );
        let policy = core.host().policy().clone();
        let console = core.module().console_import.is_some();
        let filesystem = core.module().filesystem_import.is_some();
        let (output, arc) = core.output_and_arc();
        let mut frame = LibraryCall::with_lazy_clock(output, policy, console, filesystem);
        frame.set_arc(arc);
        let outcome = frame.with_context(|ctx| {
            ready.entry.call(
                ctx,
                &[Argument::Handle(queue_id), Argument::Callback(callback)],
            )
        });
        let report = frame.report_texts();
        Some(finish(outcome, &report, &self.library, ready, span))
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
        let await_entry = (self.thunks)("bn_rt_dispatch_await")?;
        let ticket_id = match handle_argument(ticket, span) {
            Ok(Argument::Handle(id)) => id,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let timeout_ms = match int_argument(timeout, span) {
            Ok(Argument::Int64(ms)) => ms,
            Ok(_) => return None,
            Err(diag) => return Some(Err(diag)),
        };
        let policy = core.host().policy().clone();
        let console = core.module().console_import.is_some();
        let filesystem = core.module().filesystem_import.is_some();
        let (output, arc) = core.output_and_arc();
        let mut frame = LibraryCall::with_lazy_clock(output, policy, console, filesystem);
        frame.set_arc(arc);
        let outcome = frame.with_context(|ctx| {
            await_entry.call(
                ctx,
                &[Argument::Handle(ticket_id), Argument::Int64(timeout_ms)],
            )
        });
        let report = frame.report_texts();
        let value = match outcome {
            Ok(bn_abi::thunk::Value::CallbackResult { kind, bits, ptr }) => {
                let raw = crate::library_call::unpack_callback_result(kind, bits, ptr);
                coerce_await_result(raw, ty)
            }
            Ok(_) => Value::Null,
            Err(failure) => error_value(&report, failure.status),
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

fn coerce_await_result(value: Value, expected: &bn_types::Type) -> Value {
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
    // A `stop` member crosses as `T OR Error`; only a failure reads otherwise.
    let result = match result {
        ResultConvention::ValueOrStop(value) => ResultConvention::ValueOrError(value),
        other => other,
    };
    Some(match result {
        ResultConvention::Void => ResultShape::Void,
        ResultConvention::VoidOrError => ResultShape::VoidOrError,
        ResultConvention::Value(AbiType::Int32) => ResultShape::Int32,
        ResultConvention::Value(AbiType::Int64) => ResultShape::Int64,
        ResultConvention::Value(AbiType::Float64) => ResultShape::Float64,
        ResultConvention::Value(AbiType::Boolean) => ResultShape::Boolean,
        ResultConvention::Value(AbiType::String) => ResultShape::String,
        ResultConvention::Value(AbiType::Handle) => ResultShape::Handle,
        ResultConvention::ValueOrError(AbiType::String) => ResultShape::StringOrError,
        ResultConvention::ValueOrError(AbiType::Address) => ResultShape::AddressOrError,
        ResultConvention::ValueOrError(AbiType::Handle) => ResultShape::HandleOrError,
        ResultConvention::ValueOrError(AbiType::Int64) => ResultShape::Int64OrError,
        ResultConvention::ValueOrError(AbiType::Float64) => ResultShape::Float64OrError,
        ResultConvention::ValueOrError(AbiType::Boolean) => ResultShape::BooleanOrError,
        ResultConvention::ValueOrNa(AbiType::Float64) => ResultShape::Float64OrNa,
        ResultConvention::ValueOrNaOrError(AbiType::Int64) => ResultShape::Int64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Float64) => ResultShape::Float64OrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::String) => ResultShape::StringOrNaOrError,
        ResultConvention::ValueOrNaOrError(AbiType::Boolean) => ResultShape::BooleanOrNaOrError,
        ResultConvention::ErrorOrNa => ResultShape::ErrorOrNa,
        ResultConvention::Value(_)
        | ResultConvention::ValueOrError(_)
        | ResultConvention::ValueOrNa(_)
        | ResultConvention::ValueOrNaOrError(_)
        | ResultConvention::ValueOrStop(_) => return None,
    })
}

fn hook(path: &str, symbol: &str, thunks: ThunkLookup) -> Result<&'static Entry, Diagnostic> {
    let Some(entry) = thunks(symbol) else {
        return Err(missing(path, symbol));
    };
    let parameters = entry.parameters();
    let handle = matches!(parameters.first(), Some(Word::Handle));
    // A member that is also the hook (`Close`) returns `VOID OR Error`: the
    // same status call of one handle.
    let status = matches!(
        entry.result(),
        ResultShape::Status | ResultShape::VoidOrError
    );
    if entry.context_first() && parameters.len() == 1 && handle && status {
        Ok(entry)
    } else {
        Err(shape(path, symbol))
    }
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
        (Word::Region(element), AbiType::Vector) => crate::native_vector::Layout::of(element)
            .is_some_and(crate::native_vector::Layout::is_number),
        _ => false,
    }
}

fn class_of(library: &str, member: &str) -> String {
    member
        .split_once('.')
        .map_or_else(|| library.to_owned(), |(class, _rest)| class.to_owned())
}

struct Marshalled {
    arguments: Vec<Argument>,
    records: Vec<Vec<u64>>,
    vectors: Vec<crate::native_vector::Packed>,
    /// Writable regions: the index of their buffer in `vectors` and its layout.
    regions: Vec<(usize, crate::native_vector::Layout)>,
    held: Vec<*mut std::ffi::c_char>,
}

impl Marshalled {
    /// What the library left in each writable region, in parameter order.
    fn written_regions(&self) -> Vec<Vec<Value>> {
        self.regions
            .iter()
            .filter_map(|(index, _layout)| {
                self.vectors
                    .get(*index)
                    .map(crate::native_vector::Packed::values)
            })
            .collect()
    }
}

impl Drop for Marshalled {
    fn drop(&mut self) {
        for pointer in &self.held {
            let _ = bn_rt_str_release(*pointer);
        }
    }
}

fn marshal_with_pins(
    entry: &Entry,
    arguments: &[Value],
    fields: FieldLookup,
    pinned_args: &[(usize, bn_abi::thunk::VectorArgument)],
    callback_host: Option<(&bn_ir::Module, &crate::HostEnv)>,
    span: Span,
) -> Result<Marshalled, Diagnostic> {
    if arguments.len() != entry.parameters().len() {
        return Err(crate::type_mismatch(
            entry.parameters().len(),
            arguments.len(),
            entry.symbol(),
            span,
        ));
    }
    let mut marshalled = Marshalled {
        arguments: Vec::new(),
        records: Vec::new(),
        vectors: Vec::new(),
        regions: Vec::new(),
        held: Vec::new(),
    };
    for (index, (word, value)) in entry.parameters().iter().zip(arguments.iter()).enumerate() {
        let argument = if let Some((_, pinned)) = pinned_args.iter().find(|(i, _)| *i == index) {
            Argument::Region(*pinned)
        } else {
            one_argument(word, value, fields, callback_host, &mut marshalled, span)?
        };
        marshalled.arguments.push(argument);
    }
    Ok(marshalled)
}

fn one_argument(
    word: &Word,
    value: &Value,
    fields: FieldLookup,
    callback_host: Option<(&bn_ir::Module, &crate::HostEnv)>,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    match word {
        Word::Int32 => int32_argument(value, span),
        Word::Int64 => int_argument(value, span),
        Word::Float64 => float_argument(value, span),
        Word::Boolean => boolean_argument(value, span),
        Word::Vector(element) => vector_argument(element, value, marshalled, span),
        Word::Region(element) => region_argument(element, value, marshalled, span),
        Word::String => string_argument(value, marshalled, span),
        Word::Endpoint => endpoint_argument(value, marshalled, span),
        Word::Cidr => cidr_argument(value, marshalled, span),
        Word::Address => address_argument(value, marshalled, span),
        Word::Handle => handle_argument(value, span),
        Word::Struct(name) => struct_argument(name, value, fields, marshalled, span),
        Word::Callback => callback_argument(value, callback_host, span),
    }
}

fn int32_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    // `DATE` and `TIME` cross as `int32_t`, as a compiled program passes them.
    let number = match value {
        Value::Date(days) => return Ok(Argument::Int32(*days)),
        Value::Time(time) => i128::from(*time),
        Value::Integer(number, _) => *number,
        _ => {
            return Err(crate::type_mismatch(
                "INT32",
                "non-integer",
                library_call(),
                span,
            ));
        }
    };
    let Ok(narrow) = i32::try_from(number) else {
        return Err(crate::runtime_error(
            bn_diag::DiagId::NUMERIC_OVERFLOW,
            library_call(),
            span,
        ));
    };
    Ok(Argument::Int32(narrow))
}

fn float_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Float(number, _) = value else {
        return Err(crate::type_mismatch(
            "FLOAT",
            "non-float",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Float64(*number))
}

fn boolean_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Boolean(flag) = value else {
        return Err(crate::type_mismatch(
            "BOOLEAN",
            "non-boolean",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Boolean(i32::from(*flag)))
}

fn vector_argument(
    element: &str,
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Some(layout) = crate::native_vector::Layout::of(element) else {
        return Err(crate::type_mismatch(
            element,
            bn_catalog::text("modules", "msg.vector_element"),
            library_call(),
            span,
        ));
    };
    let Value::Vector(items) = value else {
        return Err(crate::type_mismatch(
            element,
            "non-vector",
            library_call(),
            span,
        ));
    };
    // The elements' own type, as `bnc` passes the argument's element code;
    // an empty vector has none and crosses as declared.
    let layout = items
        .first()
        .and_then(crate::native_vector::Layout::of_value)
        .unwrap_or(layout);
    let packed = layout.pack(items, &mut marshalled.held, span)?;
    let argument = packed.argument(layout, span)?;
    marshalled.vectors.push(packed);
    Ok(Argument::Vector(argument))
}

/// A writable region arrives as the vector of its current elements
/// ([`crate::native_vector::read_regions`]); its buffer is read back after the call.
fn region_argument(
    element: &str,
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Argument::Vector(argument) = vector_argument(element, value, marshalled, span)? else {
        return Err(crate::type_mismatch(
            element,
            "region",
            library_call(),
            span,
        ));
    };
    if let Some(layout) = crate::native_vector::Layout::of(element) {
        marshalled
            .regions
            .push((marshalled.vectors.len().saturating_sub(1), layout));
    }
    Ok(Argument::Region(argument))
}

/// An `int64_t` argument. A `UINT64` crosses as its bits, as a compiled
/// program passes it and as [`integer_result`] reads it back.
fn int_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    let Value::Integer(number, kind) = value else {
        return Err(crate::type_mismatch(
            "INT64",
            "non-integer",
            library_call(),
            span,
        ));
    };
    let narrow = if *kind == IntegerType::UInt64 {
        u64::try_from(*number).map(|bits| i64::from_ne_bytes(bits.to_ne_bytes()))
    } else {
        i64::try_from(*number)
    };
    let Ok(narrow) = narrow else {
        return Err(crate::runtime_error(
            bn_diag::DiagId::NUMERIC_OVERFLOW,
            library_call(),
            span,
        ));
    };
    Ok(Argument::Int64(narrow))
}

fn alloc_c_string(
    text: &str,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<*const std::ffi::c_char, Diagnostic> {
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_catalog::text("string", "msg.string_size_fits_address_space"),
            span,
        ));
    }
    marshalled.held.push(pointer);
    Ok(pointer.cast_const())
}

fn endpoint_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "ENDPOINT",
            "non-record",
            library_call(),
            span,
        ));
    };
    let address_text = match record.get(0) {
        Some(Value::String(address)) => address.as_ref(),
        Some(Value::Record {
            record: address_record,
        }) => {
            let Some(Value::String(address)) = address_record.get(0) else {
                return Err(crate::type_mismatch(
                    "ENDPOINT",
                    "malformed address record",
                    library_call(),
                    span,
                ));
            };
            address.as_ref()
        }
        _ => {
            return Err(crate::type_mismatch(
                "ENDPOINT",
                "malformed record",
                library_call(),
                span,
            ));
        }
    };
    let Some(Value::Integer(port, _)) = record.get(1) else {
        return Err(crate::type_mismatch(
            "ENDPOINT",
            "malformed record",
            library_call(),
            span,
        ));
    };
    let port = i32::try_from(*port).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    let address = alloc_c_string(address_text, marshalled, span)?;
    Ok(Argument::Endpoint(bn_abi::thunk::EndpointArgument {
        address,
        port,
    }))
}

fn cidr_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "CIDR",
            "non-record",
            library_call(),
            span,
        ));
    };
    let (Some(Value::String(net)), Some(Value::Integer(prefix, _))) =
        (record.get(0), record.get(1))
    else {
        return Err(crate::type_mismatch(
            "CIDR",
            "malformed record",
            library_call(),
            span,
        ));
    };
    let prefix = i32::try_from(*prefix).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    let net = alloc_c_string(net.as_ref(), marshalled, span)?;
    Ok(Argument::Cidr(bn_abi::thunk::CidrArgument { net, prefix }))
}

fn address_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            "ADDRESS",
            "non-record",
            library_call(),
            span,
        ));
    };
    let Some(Value::String(text)) = record.get(0) else {
        return Err(crate::type_mismatch(
            "ADDRESS",
            "malformed record",
            library_call(),
            span,
        ));
    };
    let pointer = alloc_c_string(text.as_ref(), marshalled, span)?;
    Ok(Argument::Address(pointer))
}

fn callback_argument(
    value: &Value,
    callback_host: Option<(&bn_ir::Module, &crate::HostEnv)>,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Function(name) = value else {
        return Err(crate::type_mismatch(
            "FUNCTION",
            "non-function",
            library_call(),
            span,
        ));
    };
    let Some((module, host)) = callback_host else {
        return Err(crate::type_mismatch(
            "FUNCTION",
            "callback",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Callback(crate::library_call::build_web_callback(
        module.clone(),
        name.to_string(),
        host.fork_for_task(),
    )))
}

fn string_argument(
    value: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    if matches!(value, Value::Null) {
        return Ok(Argument::String(std::ptr::null()));
    }
    let Value::String(text) = value else {
        return Err(crate::type_mismatch(
            "STRING",
            "non-string",
            library_call(),
            span,
        ));
    };
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_catalog::text("string", "msg.string_size_fits_address_space"),
            span,
        ));
    }
    marshalled.held.push(pointer);
    Ok(Argument::String(pointer))
}

fn handle_argument(value: &Value, span: Span) -> Result<Argument, Diagnostic> {
    // A program's `FS.File` is a handle of the runtime's file table, the
    // one a compiled program passes (BDFL decision, 2026-11-19).
    if let Value::File(id) = value {
        return Ok(Argument::Handle(*id));
    }
    let Value::LibraryHandle { id, .. } = value else {
        return Err(crate::type_mismatch(
            "handle",
            "non-handle",
            library_call(),
            span,
        ));
    };
    Ok(Argument::Handle(*id))
}

fn struct_argument(
    name: &str,
    value: &Value,
    fields: FieldLookup,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<Argument, Diagnostic> {
    let Value::Record { record } = value else {
        return Err(crate::type_mismatch(
            name,
            "non-struct",
            library_call(),
            span,
        ));
    };
    let Some(layout) = fields(name) else {
        return Err(crate::type_mismatch(
            name,
            bn_catalog::text("modules", "msg.unknown_struct"),
            library_call(),
            span,
        ));
    };
    if record.len() != layout.len() || !struct_slots_fit() {
        return Err(crate::type_mismatch(
            layout.len(),
            record.len(),
            library_call(),
            span,
        ));
    }
    let mut words = Vec::with_capacity(layout.len());
    for (kind, field) in layout.iter().zip(record.iter()) {
        words.push(struct_word(*kind, field, marshalled, span)?);
    }
    marshalled.records.push(words);
    let Some(stored) = marshalled.records.last() else {
        return Err(crate::type_mismatch(name, "struct", library_call(), span));
    };
    Ok(Argument::Struct(stored.as_ptr().cast::<()>()))
}

fn struct_slots_fit() -> bool {
    size_of::<*const std::ffi::c_char>() == size_of::<u64>()
        && align_of::<*const std::ffi::c_char>() <= align_of::<u64>()
        && size_of::<i64>() == size_of::<u64>()
}

fn struct_word(
    kind: FieldKind,
    field: &Value,
    marshalled: &mut Marshalled,
    span: Span,
) -> Result<u64, Diagnostic> {
    match kind {
        FieldKind::String => string_word(field, marshalled, span),
        FieldKind::Int64 => int_word(field, span),
    }
}

fn string_word(field: &Value, marshalled: &mut Marshalled, span: Span) -> Result<u64, Diagnostic> {
    let Value::String(text) = field else {
        return Err(crate::type_mismatch(
            "STRING",
            "non-string",
            library_call(),
            span,
        ));
    };
    let pointer = c_string_from_bytes(text.as_bytes());
    if pointer.is_null() {
        return Err(crate::runtime_error(
            bn_diag::DiagId::ALLOCATION_TOO_LARGE,
            bn_catalog::text("string", "msg.string_size_fits_address_space"),
            span,
        ));
    }
    marshalled.held.push(pointer);
    u64::try_from(pointer as usize)
        .map_err(|_| crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span))
}

fn int_word(field: &Value, span: Span) -> Result<u64, Diagnostic> {
    let Value::Integer(number, _) = field else {
        return Err(crate::type_mismatch(
            "INT64",
            "non-integer",
            library_call(),
            span,
        ));
    };
    let narrow = i64::try_from(*number).map_err(|_| {
        crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span)
    })?;
    Ok(u64::from_ne_bytes(narrow.to_ne_bytes()))
}

fn finish(
    outcome: Result<bn_abi::thunk::Value, Failure>,
    report: &ReportTexts,
    library: &str,
    member: &Member,
    span: Span,
) -> Result<Value, Diagnostic> {
    Ok(match outcome {
        Ok(bn_abi::thunk::Value::None) => Value::Null,
        Ok(bn_abi::thunk::Value::NotAvailable) => Value::NotAvailable,
        Ok(bn_abi::thunk::Value::Boolean(flag)) => Value::Boolean(flag),
        Ok(bn_abi::thunk::Value::Int64(number)) => integer_result(number, member.entry, span)?,
        Ok(bn_abi::thunk::Value::Float64(number)) => float_result(number, member.entry),
        Ok(bn_abi::thunk::Value::String(pointer)) => {
            let text = string_text(pointer).unwrap_or_default();
            let _ = bn_rt_str_release(pointer);
            Value::String(shared_string(text))
        }
        Ok(bn_abi::thunk::Value::Address(pointer)) => {
            let text = string_text(pointer).unwrap_or_default();
            let _ = bn_rt_str_release(pointer);
            Value::Record {
                record: bn_value::RecordValue::new(
                    shared_string("HOST.Net.Address"),
                    vec![Value::String(shared_string(text))],
                ),
            }
        }
        Ok(bn_abi::thunk::Value::Handle(0)) => Value::Null,
        Ok(bn_abi::thunk::Value::Handle(id)) => {
            let (provider, kind) = handle_class(library, member);
            Value::LibraryHandle {
                provider: shared_string(provider),
                kind: shared_string(kind),
                id,
            }
        }
        Ok(bn_abi::thunk::Value::CallbackResult { kind, bits, ptr }) => {
            crate::library_call::unpack_callback_result(kind, bits, ptr)
        }
        Err(_) if !member.stops.is_empty() => return Err(stop(report, member, span)),
        Err(failure) => error_value(report, failure.status),
    })
}

/// The diagnostic a `stop` member raises at the call: the declared run-time
/// error its report names, or `LIBRARY_CONTRACT_BROKEN` when the report names
/// none or an id the record does not declare.
fn stop(report: &ReportTexts, member: &Member, span: Span) -> Diagnostic {
    let reported = if report.code == bn_abi::BN_STOP {
        report.message.as_str()
    } else {
        ""
    };
    let declared = member
        .stops
        .iter()
        .copied()
        .find(|id| id.code() == reported);
    let (id, facts) = if let Some(id) = declared {
        (
            id,
            bn_diag::library_stop::facts(id, &member.name).unwrap_or_default(),
        )
    } else {
        let detail = if reported.is_empty() {
            bn_diag::library_stop::unnamed(&member.name)
        } else {
            bn_diag::library_stop::undeclared(&member.name, &reported)
        };
        (
            bn_diag::DiagId::LIBRARY_CONTRACT_BROKEN,
            vec![("detail", detail)],
        )
    };
    let args = facts
        .into_iter()
        .map(|(name, value)| (name.to_owned(), bn_diag::DiagnosticValue::Text(value)))
        .collect();
    let label = bn_diag::Label {
        span,
        style: bn_diag::LabelStyle::Primary,
        text: None,
    };
    Diagnostic::structured(id, args, vec![label]).unwrap_or_else(|text| Diagnostic {
        code: id.code(),
        message: text.into(),
        span,
        structured: None,
    })
}

/// The library and class of a handle result: the declared result type
/// (`BNData.DataFrame` names another library's class), or for a constructor
/// the member's own class.
fn handle_class<'a>(library: &'a str, member: &'a Member) -> (&'a str, &'a str) {
    let declared = member.entry.declared();
    if declared.is_empty() {
        return (library, member.handle_class.as_str());
    }
    declared.split_once('.').unwrap_or((library, declared))
}

/// The integer type the module declares for the result; an `int32_t` result
/// without a declaration is `INT32`, any other `INT64`.
fn integer_kind(entry: &Entry) -> IntegerType {
    match bn_types::scalar_test_type(entry.declared()) {
        Some(bn_types::Type::Integer(kind)) => kind,
        _ if entry.result() == ResultShape::Int32 => IntegerType::Int32,
        _ => IntegerType::Int64,
    }
}

/// A `UINT64` result crosses as the bits of an `int64_t`; any other kind is
/// the value itself, refused when it does not fit the declared type.
fn integer_result(number: i64, entry: &Entry, span: Span) -> Result<Value, Diagnostic> {
    let overflow = || crate::runtime_error(bn_diag::DiagId::NUMERIC_OVERFLOW, library_call(), span);
    // `DATE` and `TIME` cross as `int32_t`, as a compiled program reads them.
    match entry.declared() {
        DATE_TYPE => {
            return i32::try_from(number)
                .map(Value::Date)
                .map_err(|_| overflow());
        }
        TIME_TYPE => {
            return u32::try_from(number)
                .map(Value::Time)
                .map_err(|_| overflow());
        }
        _ => {}
    }
    let kind = integer_kind(entry);
    let value = if kind == IntegerType::UInt64 {
        i128::from(u64::from_ne_bytes(number.to_ne_bytes()))
    } else {
        i128::from(number)
    };
    let (low, high) = crate::numeric::integer_range(kind);
    if value < low || value > high {
        return Err(crate::conversion_overflow(value, kind, span));
    }
    Ok(Value::Integer(value, kind))
}

/// A `double` result keeps the floating type the module declares.
fn float_result(number: f64, entry: &Entry) -> Value {
    match bn_types::scalar_test_type(entry.declared()) {
        Some(bn_types::Type::Float(kind)) => Value::Float(number, kind),
        _ => Value::Float(number, FloatType::Float64),
    }
}

fn error_value(report: &ReportTexts, status: i32) -> Value {
    let code = if report.code == 0 {
        status
    } else {
        report.code
    };
    Value::error_report(
        code,
        &report.operation,
        report.message.clone(),
        report.cause.clone(),
    )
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
    let span = call_span();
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

fn call_span() -> Span {
    let position = Position {
        source_id: SourceId::UNKNOWN,
        revision: Revision::UNKNOWN,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span {
        start: position,
        end: position,
    }
}
