// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::{
    collections::HashMap,
    io::{BufRead, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub use bn_runtime_instrumentation::{Event, EventConsumer, EventContext, EventEmitter};
use bn_value::{RecordValue, Value, shared_string};

pub mod temporal;

mod allocation;
mod class_reach;
mod collections;
mod compare;
mod debug;
/// The binding [`DebugRun::reaches`] is asked about.
pub use bn_ir::SymbolId;
pub(crate) use debug::{
    BindingReach, DebugControl, DebugHook, DebugTrap, DebugViewControl, Observers,
};
pub use debug::{
    DEBUG_TRAP_FRAMES, DebugAnswer, DebugDecision, DebugPause, DebugRun, DebugTrapFrame,
    DebugVariable, DebugView, Debugger,
};

pub use executor::{KeptBindings, KeptView};

mod diagnostics;
pub mod error_stream;
mod frame_storage;
mod helpers;
mod library_call;
pub mod native_provider;
mod native_vector;
mod numeric;
pub mod provider;
mod render;
pub mod run_failure;
pub mod session;
mod stack;
mod static_table;
pub use stack::spawn_program_thread;
pub(crate) use stack::{stack_address, stack_budget, stack_overflow};
pub mod task_output;
mod temporal_ops;

pub use library_call::{LibraryCall, LibraryFiles, LibraryOwner};
pub use session::{ArcInspection, ExecutionResult, InteractiveSession};

// Helpers a provider (the `bn` crate's `libraries`/`hosts`) may use. They are the
// core's value/diagnostic vocabulary, not language semantics.
pub use {
    collections::{
        collect_indices as collect_indices_pub, unsigned_indices as unsigned_indices_pub,
    },
    compare::equals as equals_pub,
    diagnostics::{
        index_out_of_bounds, index_out_of_bounds as index_out_of_bounds_pub,
        integer_from_i128_count, integer_from_i128_count as integer_from_i128_count_pub,
        name_not_found, runtime_error, runtime_error as runtime_error_pub, type_mismatch,
    },
    executor::{conversion_overflow, integer_from_count_pub, numeric_overflow},
    helpers::require_arity as require_arity_pub,
    is_not_available as is_not_available_pub,
    numeric::{
        boolean as boolean_pub, integer as integer_pub, number_as_float as number_as_float_pub,
        parse_val as parse_val_pub,
    },
    render::render as render_pub,
};

use allocation::{add_sizes, display_element, pointer_element_default, pointer_element_size};
#[cfg(test)]
use compare::is_value;
use compare::{
    equals, host_file_member, is_host_file_type, is_value_in_module, same_member,
    value_matches_type,
};
use frame_storage::{FramePool, IdSet, SymbolSlots, ValueSlots};
use helpers::{
    constant_value, default_function_owner, empty_named, find_block, require_arity, set, value,
};
use numeric::{
    boolean, exit_code, float_kind, float_value, integer, integer_kind, integer_width,
    is_float_value, number_as_float, ordered, parse_float, parse_integer,
};
use render::render;
use temporal_ops::{is_temporal_builtin, temporal_call};

use bn_diag::Diagnostic;
pub use bn_ir::Module;
use bn_ir::{
    BinaryOp, Function, Instruction, ModuleId, Terminator, UnaryOp, ValidatedModule, ValueId,
    validate_module,
};
use bn_runtime::{Handle, Heap};
use bn_source::Span;
use bn_types::{FloatType, IntegerType, PointerLength, Type, integer_byte_size, static_size_of};

#[must_use]
pub fn is_not_available(value: &Value) -> bool {
    matches!(value, Value::NotAvailable)
}

/// Host-supplied arguments and clocks for one `bni run` execution.
pub struct HostEnv {
    arguments: Vec<String>,
    clock: ClockKind,
    random_state: AtomicU64,
    /// Execution policy: capability bits, HOST.Exec ceilings and filesystem scope.
    policy: bn_rt::Policy,
    libraries: provider::Providers,
    hosts: provider::Providers,
    /// Where `EPRINT` writes.
    error_stream: error_stream::ErrorStream,
    /// How a diagnostic ends a task or a callback; shared with them.
    run_failures: run_failure::RunFailures,
    /// Files libraries hold open until `file_close`; shared with the program's tasks.
    library_files: LibraryFiles,
    /// Watches the tasks and callbacks of the program too.
    debugger: Option<std::sync::Arc<dyn Debugger>>,
}

impl std::fmt::Debug for HostEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostEnv")
            .field("arguments", &self.arguments)
            .field("clock", &self.clock)
            .field("policy", &self.policy)
            .field("libraries", &self.libraries)
            .field("hosts", &self.hosts)
            .finish_non_exhaustive()
    }
}

impl Clone for HostEnv {
    fn clone(&self) -> Self {
        Self {
            arguments: self.arguments.clone(),
            clock: self.clock.clone(),
            random_state: AtomicU64::new(self.random_state.load(Ordering::Relaxed)),
            policy: self.policy.clone(),
            libraries: self.libraries.clone(),
            hosts: self.hosts.clone(),
            error_stream: self.error_stream.clone(),
            run_failures: self.run_failures.clone(),
            library_files: std::sync::Arc::clone(&self.library_files),
            debugger: self.debugger.clone(),
        }
    }
}

#[derive(Clone, Debug)]
enum ClockKind {
    System,
    Fixed {
        timestamp_ms: i64,
        monotonic_ns: i64,
    },
}

impl HostEnv {
    #[must_use]
    pub fn system(arguments: Vec<String>) -> Self {
        let policy = bn_rt::Policy::unrestricted();
        Self::with(arguments, ClockKind::System, host_random_seed(), policy)
    }

    #[must_use]
    pub fn fixed(arguments: Vec<String>, timestamp_ms: i64, monotonic_ns: i64) -> Self {
        let clock = ClockKind::Fixed {
            timestamp_ms,
            monotonic_ns,
        };
        Self::with(arguments, clock, 1, bn_rt::Policy::unrestricted())
    }

    /// Creates an untrusted sandbox environment that is fail-closed by default:
    /// filesystem access is completely denied unless explicitly configured with roots.
    #[must_use]
    pub fn sandbox(arguments: Vec<String>) -> Self {
        let mut policy = bn_rt::Policy::unrestricted();
        policy.deny_filesystem();
        policy.deny_exec();
        policy.deny_keyboard();
        Self::with(arguments, ClockKind::System, host_random_seed(), policy)
    }

    fn with(
        arguments: Vec<String>,
        clock: ClockKind,
        seed: u64,
        mut policy: bn_rt::Policy,
    ) -> Self {
        policy.set_program_file(arguments.first().map(std::path::Path::new));
        Self {
            arguments,
            clock,
            random_state: AtomicU64::new(seed),
            policy,
            libraries: provider::Providers::default(),
            hosts: provider::Providers::default(),
            error_stream: error_stream::ErrorStream::standard(),
            run_failures: run_failure::RunFailures::default(),
            library_files: LibraryFiles::default(),
            debugger: None,
        }
    }

    /// Whether the host provides `HOST.FileSystem` at all. A policy that
    /// denies every path still provides it (each operation returns an
    /// `Error`); `without_filesystem` (a notebook kernel) does not.
    #[must_use]
    pub fn provides_filesystem(&self) -> bool {
        self.policy.allows(bn_rt::POLICY_FILESYSTEM)
    }

    /// Whether the host provides `HOST.Keyboard` at all. A startup configuration
    /// (`host.keyboard.mode = "deny"`) still enters `Start` so each operation
    /// returns `Error` (`POLICY_DENIED`); `without_keyboard` / `sandbox` does not.
    #[must_use]
    pub fn provides_keyboard(&self) -> bool {
        self.policy.provides_keyboard()
    }

    /// Refuses, before `Start`, a module that imports a capability this host
    /// does not provide at all. A policy that denies every operation still
    /// provides the capability: each operation then returns an `Error`.
    ///
    /// # Errors
    ///
    /// `HOST_CAPABILITY_UNAVAILABLE` at the first unprovided import.
    pub(crate) fn refuse_unprovided(&self, module: &Module) -> Result<(), Diagnostic> {
        let refusals = [
            (
                self.provides_filesystem(),
                module.host_uses.filesystem,
                bn_catalog::text("frontend", "msg.host_filesystem_not_provided"),
            ),
            (
                self.provides_keyboard(),
                module.host_uses.keyboard,
                bn_catalog::keyboard::ERR_HOST_NOT_PROVIDED,
            ),
        ];
        for (provided, used, message) in refusals {
            if !provided && let Some(span) = used {
                return Err(runtime_error(
                    bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
                    message,
                    span,
                ));
            }
        }
        Ok(())
    }

    /// Creates an environment that denies the filesystem capability.
    #[must_use]
    pub fn without_filesystem(mut self) -> Self {
        self.policy.deny_filesystem();
        self
    }

    /// Creates an environment that denies the keyboard capability before `Start`.
    #[must_use]
    pub fn without_keyboard(mut self) -> Self {
        self.policy.deny_keyboard();
        self
    }

    /// Denies HOST.Exec capability for this execution.
    #[must_use]
    pub fn without_exec(mut self) -> Self {
        self.policy.deny_exec();
        self
    }

    /// Reduces the HOST.Exec wall-clock ceiling. Values above 60 seconds are clamped
    /// to the compiled default (D-H1-02: policy may reduce, never exceed).
    #[must_use]
    pub fn with_exec_timeout_secs(mut self, seconds: u64) -> Self {
        self.policy
            .reduce_exec_timeout(std::time::Duration::from_secs(seconds));
        self
    }

    /// Reduces the per-stream HOST.Exec capture ceiling. Values above 16 MiB are
    /// clamped to the compiled default (D-H1-02).
    #[must_use]
    pub fn with_exec_capture_limit(mut self, bytes: usize) -> Self {
        self.policy.reduce_exec_capture_limit(bytes);
        self
    }

    /// Restricts writes while preserving the default read capability.
    #[must_use]
    pub fn without_filesystem_writes(mut self) -> Self {
        self.policy.fs_mut().set_read_only();
        self
    }

    /// Restricts filesystem reads and writes to canonicalized directory roots.
    ///
    /// Existing roots must be directories. An empty root list denies that
    /// operation; passing both lists empty denies all filesystem access.
    ///
    /// # Errors
    ///
    /// Returns an error when a configured root does not exist or is not a
    /// directory.
    pub fn with_filesystem_roots(
        mut self,
        read_roots: Vec<PathBuf>,
        write_roots: Vec<PathBuf>,
    ) -> Result<Self, &'static str> {
        let canonicalize_roots = |roots: Vec<PathBuf>| {
            roots
                .into_iter()
                .map(|root| {
                    bn_rt::secure_fs::RootedDir::new(&root)
                        .map_err(|_| "filesystem policy root cannot be opened")
                })
                .collect::<Result<Vec<_>, _>>()
        };
        *self.policy.fs_mut() = bn_rt::FsPolicy::rooted(
            canonicalize_roots(read_roots)?,
            canonicalize_roots(write_roots)?,
        );
        Ok(self)
    }

    pub fn timestamp_ms(&self) -> i64 {
        match self.clock {
            ClockKind::Fixed { timestamp_ms, .. } => timestamp_ms,
            ClockKind::System => bn_rt::timestamp_ms(),
        }
    }

    pub fn monotonic_ns(&self) -> i64 {
        match self.clock {
            ClockKind::Fixed { monotonic_ns, .. } => monotonic_ns,
            ClockKind::System => bn_rt::monotonic_ns(),
        }
    }
}

mod host_env;
mod support;
use support::host_random_seed;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[derive(Clone, Debug)]
struct Instance {
    fields: Box<[Value]>,
}

/// The bindings of one call that ownership needs at run time. Every `Load`
/// asks both questions, so neither may hash with `SipHash`.
struct OwnershipFrame<'a> {
    /// Ended by `RELEASE` (`EndBinding`) and not stored again.
    released_symbols: IdSet<SymbolId>,
    /// `AS WEAK` locals, which read `NULL` once their object is gone: the
    /// function's own set, borrowed for the call.
    weak_symbols: &'a std::collections::HashSet<SymbolId>,
}

impl<'a> OwnershipFrame<'a> {
    fn new(weak_symbols: &'a std::collections::HashSet<SymbolId>) -> Self {
        Self {
            released_symbols: IdSet::default(),
            weak_symbols,
        }
    }

    #[inline]
    fn is_released(&self, symbol: SymbolId) -> bool {
        !self.released_symbols.is_empty() && self.released_symbols.contains(&symbol)
    }

    #[inline]
    fn clear_released(&mut self, symbol: SymbolId) {
        if !self.released_symbols.is_empty() {
            self.released_symbols.remove(&symbol);
        }
    }

    /// Most functions have no `AS WEAK` local; their empty set answers
    /// without hashing.
    #[inline]
    fn is_weak(&self, symbol: SymbolId) -> bool {
        !self.weak_symbols.is_empty() && self.weak_symbols.contains(&symbol)
    }
}

type TextPositions = bn_core_text::scalar_cursor::ScalarCursors<std::sync::Weak<String>>;

pub(crate) struct Executor<'a, 'debug> {
    text_position: std::cell::RefCell<TextPositions>,
    pub(crate) module: &'a ValidatedModule,
    pub(crate) stack_base: usize,
    pub(crate) stack_budget: usize,
    pub(crate) input: &'a mut dyn BufRead,
    pub(crate) output: &'a mut dyn Write,
    /// What finished tasks wrote, until it is forwarded; one bound for all
    /// of them (0.7.md, "Isolation and conformance").
    pub(crate) async_output: crate::task_output::TaskOutput,
    /// What callbacks of the library call in progress wrote.
    pub(crate) callback_output: crate::task_output::TaskOutput,
    pub(crate) host: &'a HostEnv,
    /// The host policy narrowed to the program's capability ceiling
    /// ([`HostEnv::policy_for`]): what every library call carries.
    pub(crate) policy: bn_rt::Policy,
    pub(crate) stop_code: Option<i128>,
    pub(crate) unwinding: Option<i128>,
    pub(crate) statics: crate::static_table::StaticTable,
    pub(crate) class_init: HashMap<String, ClassInit>,
    pub(crate) arc: bn_rt::arc::ArcCore,
    pub(crate) objects: Heap<Instance>,
    pub(crate) memory: Heap<Value>,
    pub(crate) pinned_dispatch: Vec<(Handle, String)>,
    pub(crate) libraries: provider::ProviderSet,
    pub(crate) hosts: provider::ProviderSet,
    pub(crate) debug_hook: Option<DebugHook<'debug>>,
    pub(crate) debug_control: Option<DebugControl<'debug>>,
    pub(crate) debug_trap: Option<DebugTrap<'debug>>,
    pub(crate) debug_reach: Option<BindingReach<'debug>>,
    /// The frames a runtime error left so far, when a trap watches the run.
    pub(crate) trap_frames: Vec<DebugTrapFrame>,
    pub(crate) emitter: Option<&'debug mut EventEmitter>,
    pub(crate) call_depth: usize,
    pub(crate) ownership_frames: Vec<OwnershipFrame<'a>>,
    pub(crate) frame_pool: FramePool,
    /// The library member written in BN the program called and the run is
    /// inside, by its index in the module (see `call_named_resolved`).
    pub(crate) library_call: Option<(usize, Span)>,
    /// A run-time error left program code that a library body had called:
    /// it keeps its own location (see `call_named_resolved`).
    pub(crate) stop_in_program: bool,
    pub(crate) session_bindings: HashMap<SymbolId, Value>,
    pub(crate) session_captured_symbols: Option<HashMap<SymbolId, Value>>,
    pub(crate) cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Handles owned by an isolated native provider and borrowed for the
    /// duration of one callback invocation (no host ARC slot or destructor).
    pub(crate) borrowed_callback_handles: HashMap<u64, u32>,
}

impl<'a, 'debug> Executor<'a, 'debug> {
    fn new(
        module: &'a ValidatedModule,
        input: &'a mut dyn BufRead,
        output: &'a mut dyn Write,
        host: &'a HostEnv,
        debug_hook: Option<DebugHook<'debug>>,
        debug_control: Option<DebugControl<'debug>>,
        emitter: Option<&'debug mut EventEmitter>,
    ) -> Self {
        // A library that reaches the runtime by handle (a file) is checked
        // against the program's policy, as in a compiled program.
        let policy = host.policy_for(module);
        bn_rt::policy::install(&policy);
        Self {
            text_position: std::cell::RefCell::new(TextPositions::new()),
            module,
            policy,
            stack_base: stack_address(),
            stack_budget: stack_budget(),
            input,
            output,
            async_output: crate::task_output::TaskOutput::default(),
            callback_output: crate::task_output::TaskOutput::default(),
            host,
            stop_code: None,
            unwinding: None,
            statics: crate::static_table::StaticTable::default(),
            class_init: HashMap::new(),
            arc: {
                let mut arc = bn_rt::arc::ArcCore::new();
                arc.set_trace(bn_rt::arc::trace_enabled(
                    std::env::var("BN_ARC_TRACE").ok().as_deref(),
                ));
                arc
            },
            objects: Heap::default(),
            memory: Heap::default(),
            pinned_dispatch: Vec::new(),
            borrowed_callback_handles: HashMap::new(),
            libraries: host.libraries.instantiate(),
            hosts: host.hosts.instantiate(),
            debug_hook,
            debug_control,
            debug_trap: None,
            debug_reach: None,
            trap_frames: Vec::new(),
            emitter,
            call_depth: 0,
            ownership_frames: Vec::new(),
            frame_pool: FramePool::default(),
            library_call: None,
            stop_in_program: false,
            session_bindings: HashMap::new(),
            session_captured_symbols: None,
            cancel_flag: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum ClassInit {
    Running,
    Ready,
}

/// Executes the `Start` function of a validated BN IR module.
///
/// # Errors
///
/// Returns a source-spanned runtime diagnostic for invalid operations, missing
/// entry points, overflow, invalid indices, or I/O failures.
pub fn execute(
    module: &Module,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<u8, Diagnostic> {
    let host = HostEnv::system(vec!["bn".into()]);
    execute_with_host(module, input, output, &host)
}

/// Executes `Start` with injected command-line arguments and clocks.
///
/// # Errors
///
/// Returns a source-spanned runtime diagnostic for invalid operations, missing
/// entry points, overflow, invalid indices, or I/O failures.
pub fn execute_with_host(
    module: &Module,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<u8, Diagnostic> {
    let validated = validate_module(module.clone())?;
    execute_validated_with_host(&validated, input, output, host)
}

/// Executes a named function for an isolated dispatch worker and preserves its
/// returned BN value for the ticket.
///
/// # Errors
///
/// Returns the runtime diagnostic the function raises.
pub fn execute_named_with_host(
    module: &Module,
    name: &str,
    arguments: Vec<Value>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<Value, Diagnostic> {
    let module = validate_module(module.clone())?;
    match execute_named_flow_with_host(&module, name, arguments, &[], input, output, host, None)? {
        Flow::Return(value) => Ok(value.unwrap_or(Value::Null)),
        Flow::Stop(code) => {
            let code = i32::try_from(code).unwrap_or(i32::MAX);
            Ok(Value::error(
                bn_rt::task_abi::STATUS_STOPPED,
                bn_rt::task_abi::stopped_message(code).into(),
            ))
        }
    }
}

/// Runs `name` on a fresh module copy. The argument at the position of each of
/// `shares` names that library object in the copy.
#[allow(clippy::too_many_arguments, reason = "isolated task execution inputs")]
fn execute_named_flow_with_host(
    module: &ValidatedModule,
    name: &str,
    mut arguments: Vec<Value>,
    shares: &[Option<bn_rt::arc::LibraryShare>],
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    library_origin: Option<(usize, Span)>,
) -> Result<Flow, Diagnostic> {
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::FUNCTION_NOT_FOUND,
                bn_catalog::fill("frontend", "msg.function_not_found", &[("name", &name)]),
                Span::unknown(),
            )
        })?;
    // A fresh module copy: the handles it opens end with it (0.7.md,
    // "Isolation and conformance").
    bn_copy_abi::run(|| {
        debug::on_isolated_executor(module, name, input, output, host, |executor| {
            for (argument, share) in arguments.iter_mut().zip(shares) {
                if let (Value::LibraryHandle { id, .. }, Some(share)) = (argument, share) {
                    *id = executor
                        .arc
                        .adopt_library(share, bn_rt::arc::Site::default())
                        .map_err(|error| {
                            runtime_error(
                                bn_diag::DiagId::INVALID_IR,
                                error.to_string(),
                                Span::unknown(),
                            )
                        })?
                        .bits();
                }
            }
            executor.library_call = library_origin;
            let mut outcome = executor.function(function, arguments);
            if let Some((_, span)) = library_origin
                && !executor.stop_in_program
                && let Err(diagnostic) = &mut outcome
            {
                crate::executor::relocate_library_diagnostic(diagnostic, span);
            }
            executor.drain_library_objects();
            outcome
        })
    })
}
pub(crate) enum CallbackArgument {
    Value(Value),
    LibraryHandle {
        provider: String,
        kind: String,
        address: u64,
    },
    OpaqueHandle {
        provider: String,
        kind: String,
        id: u64,
    },
}

pub(crate) fn execute_callback_with_host(
    module: &ValidatedModule,
    function: &bn_ir::Function,
    resolved_arguments: Vec<CallbackArgument>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<Flow, Diagnostic> {
    debug::on_isolated_executor(module, &function.name, input, output, host, |executor| {
        let mut arguments = Vec::with_capacity(resolved_arguments.len());
        for arg in resolved_arguments {
            match arg {
                CallbackArgument::Value(value) => arguments.push(value),
                CallbackArgument::LibraryHandle {
                    provider,
                    kind,
                    address,
                } => {
                    let qualified = format!("{provider}.{kind}");
                    let id = executor
                        .arc
                        .register_library(
                            std::borrow::Cow::Owned(qualified),
                            address,
                            None,
                            bn_rt::arc::Site::default(),
                        )
                        .bits();
                    arguments.push(Value::library_handle(
                        shared_string(provider),
                        shared_string(kind),
                        id,
                    ));
                }
                CallbackArgument::OpaqueHandle { provider, kind, id } => {
                    let count = executor.borrowed_callback_handles.entry(id).or_insert(0);
                    *count = count.saturating_add(1);
                    arguments.push(Value::library_handle(
                        shared_string(provider),
                        shared_string(kind),
                        id,
                    ));
                }
            }
        }
        let outcome = executor.function(function, arguments);
        executor.drain_library_objects();
        outcome
    })
}

/// Executes a module after the language validator has produced its proof
/// object.
///
/// # Errors
///
/// Returns a runtime diagnostic for invalid operations, missing entry points,
/// capability failures, or I/O errors.
pub fn execute_validated_with_host(
    validated: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated,
        input,
        output,
        host,
        Observers {
            hook: None,
            control: None,
            emitter: None,
            trap: None,
            reach: None,
        },
    )
}

/// Executes validated IR while reporting execution events to an [`EventEmitter`].
///
/// # Errors
///
/// Returns the same runtime diagnostics as [`execute_validated_with_host`].
pub fn execute_validated_with_host_emitter(
    validated: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    emitter: Option<&mut EventEmitter>,
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated,
        input,
        output,
        host,
        Observers {
            hook: None,
            control: None,
            emitter,
            trap: None,
            reach: None,
        },
    )
}

/// Executes `Start` while reporting each interpreter instruction to a caller-owned
/// debug hook. The hook observes source spans only and cannot evaluate BN code.
///
/// # Errors
///
/// Returns the same source-spanned runtime diagnostics as [`execute_with_host`].
pub fn execute_with_host_debug(
    module: &Module,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_hook: DebugHook<'_>,
) -> Result<u8, Diagnostic> {
    let validated = validate_module(module.clone())?;
    execute_validated_with_host_debug(&validated, input, output, host, debug_hook)
}

/// Executes validated IR while reporting instruction-boundary debug events.
///
/// # Errors
///
/// Returns the same runtime diagnostics as [`execute_validated_with_host`].
pub(crate) fn execute_validated_with_host_debug(
    validated: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_hook: DebugHook<'_>,
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated,
        input,
        output,
        host,
        Observers {
            hook: Some(debug_hook),
            control: None,
            emitter: None,
            trap: None,
            reach: None,
        },
    )
}

/// Executes `Start` with an interactive debugger control callback.
///
/// The callback runs at instruction boundaries and may block to implement
/// pause/continue/step. Returning [`DebugDecision::Terminate`] stops execution
/// without evaluating further user code.
///
/// # Errors
///
/// Returns the same source-spanned runtime diagnostics as
/// [`execute_with_host`], including `DEBUG_TERMINATED` when the callback
/// requests termination.
pub fn execute_with_host_debug_control(
    module: &Module,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_control: DebugViewControl<'_>,
) -> Result<u8, Diagnostic> {
    let validated = validate_module(module.clone())?;
    execute_validated_with_host_debug_control(&validated, input, output, host, debug_control)
}

/// Executes validated IR with an interactive debugger control callback.
///
/// # Errors
///
/// Returns the same runtime diagnostics as [`execute_validated_with_host`],
/// including a termination diagnostic when the callback requests it.
pub fn execute_validated_with_host_debug_control(
    validated: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_control: DebugViewControl<'_>,
) -> Result<u8, Diagnostic> {
    let mut control = |function: &str, depth: usize, span: Span, pause: &dyn DebugPause| {
        debug_control(function, depth, span, &pause.view().shown())
    };
    execute_with_host_inner(
        validated,
        input,
        output,
        host,
        Observers {
            hook: None,
            control: Some(&mut control),
            emitter: None,
            trap: None,
            reach: None,
        },
    )
}

/// Executes validated IR under an interactive debugger: `debug_control` at
/// each instruction boundary, as [`execute_validated_with_host_debug_control`],
/// and `debug_trap` once when a runtime error is about to end the program,
/// with every frame it left.
///
/// # Errors
///
/// Returns the same runtime diagnostics as
/// [`execute_validated_with_host_debug_control`].
pub fn execute_validated_with_host_debugger(
    validated: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_control: DebugControl<'_>,
    debug_trap: DebugTrap<'_>,
    reach: BindingReach<'_>,
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated,
        input,
        output,
        host,
        Observers {
            hook: None,
            control: Some(debug_control),
            emitter: None,
            trap: Some(debug_trap),
            reach: Some(reach),
        },
    )
}

fn execute_with_host_inner(
    module: &ValidatedModule,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    observers: Observers<'_>,
) -> Result<u8, Diagnostic> {
    let Observers {
        hook: debug_hook,
        control: debug_control,
        emitter,
        trap: debug_trap,
        reach,
    } = observers;
    host.refuse_unprovided(module)?;
    let start = module.entry().ok_or_else(|| {
        runtime_error(
            bn_diag::DiagId::START_NOT_FOUND,
            "executable module requires FUNCTION Start",
            Span::unknown(),
        )
    })?;
    if !start.parameters.is_empty() {
        return Err(runtime_error(
            bn_diag::DiagId::INVALID_START,
            "FUNCTION Start cannot declare parameters",
            start.span,
        ));
    }
    let mut executor = Executor::new(
        module,
        input,
        output,
        host,
        debug_hook,
        debug_control,
        emitter,
    );
    executor.debug_trap = debug_trap;
    executor.debug_reach = reach;
    let flow = match executor
        .function(start, Vec::new())
        .and_then(|flow| host.run_failures.check_program().map(|()| flow))
    {
        Ok(flow) => flow,
        Err(diag) => {
            // What finished tasks wrote comes before the error report.
            executor.drain_async_outputs();
            let _ = executor.output.flush();
            executor.trap(&diag);
            if let Some(emitter) = executor.emitter.as_deref_mut() {
                emitter.emit(&Event::ErrorThrown {
                    code: diag.code.to_string(),
                    message: diag.message.to_string(),
                    depth: executor.call_depth,
                    span: diag.span,
                });
            }
            return Err(diag);
        }
    };
    // What finished tasks wrote and nothing awaited is still forwarded.
    executor.drain_async_outputs();
    let _ = executor.output.flush();
    // Debug builds (the test suite): every count must match the references
    // the program still holds when it ends.
    if cfg!(debug_assertions) {
        executor.verify_arc(start.span)?;
    }
    match flow {
        Flow::Return(None | Some(Value::Null)) => Ok(0),
        Flow::Return(Some(Value::Integer(code, _))) | Flow::Stop(code) => {
            exit_code(code, start.span)
        }
        Flow::Return(Some(error @ Value::Error { .. })) => Err(runtime_error(
            bn_diag::DiagId::START_ERROR,
            crate::render::render(&error),
            start.span,
        )),
        Flow::Return(Some(_)) => Err(runtime_error(
            bn_diag::DiagId::INVALID_START,
            "FUNCTION Start must return VOID or INTEGER",
            start.span,
        )),
    }
}

enum Flow {
    Return(Option<Value>),
    Stop(i128),
}
mod executor;
use diagnostics::integer_overflow;
use executor::FunctionExecution;

#[cfg(test)]
#[path = "program_tests.rs"]
mod program_tests;

#[cfg(test)]
#[path = "host_env_tests.rs"]
mod host_env_tests;
