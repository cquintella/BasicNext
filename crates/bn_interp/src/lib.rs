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
    reason = "DEC-55 tier 3: interp"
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
pub use debug::{DEBUG_TRAP_FRAMES, DebugDecision, DebugTrapFrame, DebugVariable, DebugView};
pub(crate) use debug::{DebugControl, DebugHook, DebugTrap};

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
        default_span, index_out_of_bounds, index_out_of_bounds as index_out_of_bounds_pub,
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
    equals, host_file_member, is_host_file_type, is_value_in_module, value_matches_type,
};
use frame_storage::{FramePool, IdMap, IdSet, ValueSlots};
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
    Function, Instruction, ModuleId, SymbolId, Terminator, ValidatedModule, ValueId,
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
    /// Files libraries hold open until `file_close`; shared with the program's tasks.
    library_files: LibraryFiles,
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
            library_files: std::sync::Arc::clone(&self.library_files),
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
        Self::with(arguments, ClockKind::System, host_random_seed(), policy)
    }

    fn with(arguments: Vec<String>, clock: ClockKind, seed: u64, policy: bn_rt::Policy) -> Self {
        Self {
            arguments,
            clock,
            random_state: AtomicU64::new(seed),
            policy,
            libraries: provider::Providers::default(),
            hosts: provider::Providers::default(),
            error_stream: error_stream::ErrorStream::standard(),
            library_files: LibraryFiles::default(),
        }
    }

    /// Whether the host provides `HOST.FileSystem` at all. A policy that
    /// denies every path still provides it (each operation returns an
    /// `Error`); `without_filesystem` (a notebook kernel) does not.
    #[must_use]
    pub fn provides_filesystem(&self) -> bool {
        self.policy.allows(bn_rt::POLICY_FILESYSTEM)
    }

    /// Creates an environment that denies the filesystem capability.
    #[must_use]
    pub fn without_filesystem(mut self) -> Self {
        self.policy.deny_filesystem();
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

    /// Filesystem policy in force for this host.
    #[must_use]
    pub fn filesystem(&self) -> &bn_rt::FsPolicy {
        self.policy.fs()
    }

    /// The execution policy in force for this host.
    #[must_use]
    pub fn policy(&self) -> &bn_rt::Policy {
        &self.policy
    }

    /// The program's table of files native libraries hold open.
    #[must_use]
    pub fn library_files(&self) -> LibraryFiles {
        std::sync::Arc::clone(&self.library_files)
    }

    /// Applies the HOST runtime configuration to this environment.
    ///
    /// # Errors
    ///
    /// Returns the configuration error before any user code is executed.
    pub fn narrowed_by_startup(mut self) -> Result<Self, bn_rt::policy::ConfigError> {
        self.policy.narrow_from_startup()?;
        Ok(self)
    }

    /// Replaces the library providers this host offers (CLI features, tests).
    #[must_use]
    pub fn with_libraries(mut self, libraries: provider::Providers) -> Self {
        self.libraries = libraries;
        self
    }

    /// Registers or replaces a single library provider factory on this host.
    #[must_use]
    pub fn with_library(
        mut self,
        name: impl Into<std::borrow::Cow<'static, str>>,
        factory: provider::ProviderFactory,
    ) -> Self {
        self.libraries.register(name, factory);
        self
    }

    /// Whether a provider for `name` is already registered on this host.
    #[must_use]
    pub fn has_library(&self, name: &str) -> bool {
        self.libraries.contains(name)
    }

    /// Registers or replaces a single library provider factory in place.
    pub fn register_library(
        &mut self,
        name: impl Into<std::borrow::Cow<'static, str>>,
        factory: provider::ProviderFactory,
    ) {
        self.libraries.register(name, factory);
    }

    pub fn exec_allowed(&self) -> bool {
        self.policy.exec().allowed
    }

    pub fn exec_timeout(&self) -> std::time::Duration {
        self.policy.exec().timeout
    }

    pub fn exec_capture_limit(&self) -> usize {
        self.policy.exec().capture_limit
    }

    pub fn random_state(&self) -> &AtomicU64 {
        &self.random_state
    }

    /// Replaces the HOST capability providers this host offers.
    #[must_use]
    pub fn with_hosts(mut self, hosts: provider::Providers) -> Self {
        self.hosts = hosts;
        self
    }

    #[must_use]
    pub fn fork_for_task(&self) -> Self {
        let seed = self
            .random_state
            .fetch_add(0x9E37_79B9_7F4A_7C15, std::sync::atomic::Ordering::Relaxed)
            .max(1);
        Self {
            arguments: self.arguments.clone(),
            clock: self.clock.clone(),
            random_state: AtomicU64::new(seed),
            policy: self.policy.clone(),
            libraries: self.libraries.clone(),
            hosts: self.hosts.clone(),
            error_stream: self.error_stream.clone(),
            library_files: std::sync::Arc::clone(&self.library_files),
        }
    }
}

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

    fn is_released(&self, symbol: SymbolId) -> bool {
        self.released_symbols.contains(&symbol)
    }

    /// Most functions have no `AS WEAK` local; their empty set answers
    /// without hashing.
    fn is_weak(&self, symbol: SymbolId) -> bool {
        !self.weak_symbols.is_empty() && self.weak_symbols.contains(&symbol)
    }
}

pub(crate) struct Executor<'a, 'debug> {
    pub(crate) module: &'a Module,
    /// Every callee of the module, resolved on the first call (`bn_ir::callee`).
    pub(crate) callees: std::cell::OnceCell<std::rc::Rc<bn_ir::callee::CalleeTable>>,
    pub(crate) stack_base: usize,
    pub(crate) stack_budget: usize,
    pub(crate) input: &'a mut dyn BufRead,
    pub(crate) output: &'a mut dyn Write,
    /// What finished tasks wrote, until it is forwarded; one bound for all
    /// of them (0.7.md, "Isolation and conformance").
    pub(crate) async_output: crate::task_output::TaskOutput,
    pub(crate) host: &'a HostEnv,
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
    /// The frames a runtime error left so far, when a trap watches the run.
    pub(crate) trap_frames: Vec<DebugTrapFrame>,
    pub(crate) emitter: Option<&'debug mut EventEmitter>,
    pub(crate) call_depth: usize,
    pub(crate) ownership_frames: Vec<OwnershipFrame<'a>>,
    pub(crate) frame_pool: FramePool,
    /// The run is inside a library member written in BN (see `call_named_resolved`).
    pub(crate) in_library_body: bool,
    /// A run-time error left program code that a library body had called:
    /// it keeps its own location (see `call_named_resolved`).
    pub(crate) stop_in_program: bool,
    pub(crate) session_bindings: HashMap<SymbolId, Value>,
    pub(crate) session_captured_symbols: Option<HashMap<SymbolId, Value>>,
    pub(crate) cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl<'a, 'debug> Executor<'a, 'debug> {
    fn new(
        module: &'a Module,
        input: &'a mut dyn BufRead,
        output: &'a mut dyn Write,
        host: &'a HostEnv,
        debug_hook: Option<DebugHook<'debug>>,
        debug_control: Option<DebugControl<'debug>>,
        emitter: Option<&'debug mut EventEmitter>,
    ) -> Self {
        // A library that reaches the runtime by handle (a file) is checked
        // against the program's policy, as in a compiled program.
        bn_rt::policy::install(host.policy());
        Self {
            module,
            callees: std::cell::OnceCell::new(),
            stack_base: stack_address(),
            stack_budget: stack_budget(),
            input,
            output,
            async_output: crate::task_output::TaskOutput::default(),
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
            libraries: host.libraries.instantiate(),
            hosts: host.hosts.instantiate(),
            debug_hook,
            debug_control,
            debug_trap: None,
            trap_frames: Vec::new(),
            emitter,
            call_depth: 0,
            ownership_frames: Vec::new(),
            frame_pool: FramePool::default(),
            in_library_body: false,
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
    let validated = validate_module(module.clone())?;
    let function = validated
        .as_module()
        .functions
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::FUNCTION_NOT_FOUND,
                bn_catalog::fill("frontend", "msg.function_not_found", &[("name", &name)]),
                default_span(),
            )
        })?;
    // A fresh module copy: the handles it opens end with it (0.7.md,
    // "Isolation and conformance").
    bn_copy_abi::run(|| {
        execute_named_shared_with_host(
            validated.as_module(),
            function,
            arguments,
            input,
            output,
            host,
        )
    })
}

pub(crate) fn execute_named_shared_with_host(
    module: &Module,
    function: &bn_ir::Function,
    arguments: Vec<Value>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<Value, Diagnostic> {
    let mut executor = Executor::new(module, input, output, host, None, None, None);
    let outcome = executor.function(function, arguments);
    executor.drain_library_objects();
    match outcome? {
        Flow::Return(Some(value)) => Ok(value),
        Flow::Return(None) => Ok(Value::Null),
        // `STOP` in a task ends that task only; its `AWAIT` yields `STOPPED`
        // (0.7.md, "`STOP`"). The code is in `0..255`, checked by `STOP`.
        Flow::Stop(code) => {
            let code = i32::try_from(code).unwrap_or(i32::MAX);
            Ok(Value::error(
                bn_rt::task_abi::STATUS_STOPPED,
                bn_rt::task_abi::stopped_message(code).into(),
            ))
        }
    }
}

pub(crate) enum CallbackArgument {
    Value(Value),
    LibraryHandle {
        provider: String,
        kind: String,
        address: u64,
    },
}

pub(crate) fn execute_callback_with_host(
    module: &Module,
    function: &bn_ir::Function,
    resolved_arguments: Vec<CallbackArgument>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<Value, Diagnostic> {
    let mut executor = Executor::new(module, input, output, host, None, None, None);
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
                arguments.push(Value::LibraryHandle {
                    provider: shared_string(provider),
                    kind: shared_string(kind),
                    id,
                });
            }
        }
    }
    let outcome = executor.function(function, arguments);
    executor.drain_library_objects();
    match outcome? {
        Flow::Return(Some(value)) => Ok(value),
        Flow::Return(None) => Ok(Value::Null),
        Flow::Stop(code) => Ok(Value::Integer(code, IntegerType::Int32)),
    }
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
        validated.as_module(),
        input,
        output,
        host,
        Observers {
            hook: None,
            control: None,
            emitter: None,
            trap: None,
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
        validated.as_module(),
        input,
        output,
        host,
        Observers {
            hook: None,
            control: None,
            emitter,
            trap: None,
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
        validated.as_module(),
        input,
        output,
        host,
        Observers {
            hook: Some(debug_hook),
            control: None,
            emitter: None,
            trap: None,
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
    debug_control: DebugControl<'_>,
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
    debug_control: DebugControl<'_>,
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated.as_module(),
        input,
        output,
        host,
        Observers {
            hook: None,
            control: Some(debug_control),
            emitter: None,
            trap: None,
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
) -> Result<u8, Diagnostic> {
    execute_with_host_inner(
        validated.as_module(),
        input,
        output,
        host,
        Observers {
            hook: None,
            control: Some(debug_control),
            emitter: None,
            trap: Some(debug_trap),
        },
    )
}

/// Who watches a run: a read-only hook, a debugger's control and trap, a
/// tracer.
struct Observers<'debug> {
    hook: Option<DebugHook<'debug>>,
    control: Option<DebugControl<'debug>>,
    emitter: Option<&'debug mut EventEmitter>,
    trap: Option<DebugTrap<'debug>>,
}

fn execute_with_host_inner(
    module: &Module,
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
    } = observers;
    // Only a host without the provider (`--no-filesystem`, a notebook
    // kernel) fails before Start; a policy that denies every path still
    // binds the capability and each operation returns an Error.
    if !host.provides_filesystem()
        && let Some(span) = module.host_uses.filesystem
    {
        return Err(runtime_error(
            bn_diag::DiagId::HOST_CAPABILITY_UNAVAILABLE,
            "HOST.FileSystem is not provided by this host",
            span,
        ));
    }
    let start = module.entry().ok_or_else(|| {
        runtime_error(
            bn_diag::DiagId::START_NOT_FOUND,
            "executable module requires FUNCTION Start",
            default_span(),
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
    let flow = match executor.function(start, Vec::new()) {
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

/// Runs `f` against a fresh executor for `module` and `host`, with no input
/// and discarded output. Libraries use it to run BN code off the main
/// executor (library request callbacks).
pub fn run_isolated<R>(
    module: &Module,
    host: &HostEnv,
    f: impl FnOnce(&mut dyn provider::CoreContext) -> R,
) -> R {
    // A fresh module copy, as for an `ASYNC` task.
    bn_copy_abi::run(|| {
        let mut input = std::io::Cursor::new(Vec::<u8>::new());
        let mut output = Vec::<u8>::new();
        let mut executor = Executor::new(module, &mut input, &mut output, host, None, None, None);
        f(&mut executor)
    })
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
