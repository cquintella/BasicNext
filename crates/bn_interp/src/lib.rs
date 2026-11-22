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
mod collections;
mod compare;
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
pub use stack::set_stack_budget;
pub(crate) use stack::{stack_address, stack_budget, stack_overflow};
mod temporal_ops;

pub use library_call::LibraryCall;
pub use session::{ArcInspection, ExecutionResult, InteractiveSession};

// Helpers a provider (the `bn` crate's `libraries`/`hosts`) may use. They are the
// core's value/diagnostic vocabulary, not language semantics.
pub use {
    collections::{
        collect_indices as collect_indices_pub, dataframe_index_error as dataframe_index_error_pub,
        unsigned_indices as unsigned_indices_pub,
    },
    compare::equals as equals_pub,
    executor::{conversion_overflow, integer_from_count_pub, numeric_overflow},
    helpers::require_arity as require_arity_pub,
    index_out_of_bounds as index_out_of_bounds_pub,
    integer_from_i128_count as integer_from_i128_count_pub,
    is_not_available as is_not_available_pub,
    numeric::{
        boolean as boolean_pub, integer as integer_pub, number_as_float as number_as_float_pub,
        parse_val as parse_val_pub,
    },
    render::render as render_pub,
    runtime_error as runtime_error_pub,
};

use allocation::{add_sizes, display_element, pointer_element_default, pointer_element_size};
use compare::{equals, host_file_member, is_host_file_type, is_value, value_matches_type};
use frame_storage::{FramePool, IdMap, IdSet, ValueSlots};
use helpers::{
    constant_value, default_function_owner, empty_named, find_block, require_arity, set, value,
};
use numeric::{
    boolean, exit_code, float_kind, float_value, integer, integer_kind, integer_range,
    integer_width, is_float_value, number_as_float, ordered, parse_float, parse_integer,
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

/// Host-supplied arguments and clocks for one `bn run` execution.
pub struct HostEnv {
    arguments: Vec<String>,
    clock: ClockKind,
    random_state: AtomicU64,
    /// Execution policy: capability bits, HOST.Exec ceilings and filesystem scope.
    policy: bn_rt::Policy,
    libraries: provider::Providers,
    hosts: provider::Providers,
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
        Self {
            arguments,
            clock: ClockKind::System,
            random_state: AtomicU64::new(host_random_seed()),
            policy: bn_rt::Policy::unrestricted(),
            libraries: provider::Providers::default(),
            hosts: provider::Providers::default(),
        }
    }

    #[must_use]
    pub fn fixed(arguments: Vec<String>, timestamp_ms: i64, monotonic_ns: i64) -> Self {
        Self {
            arguments,
            clock: ClockKind::Fixed {
                timestamp_ms,
                monotonic_ns,
            },
            random_state: AtomicU64::new(1),
            policy: bn_rt::Policy::unrestricted(),
            libraries: provider::Providers::default(),
            hosts: provider::Providers::default(),
        }
    }

    /// Creates an untrusted sandbox environment that is fail-closed by default:
    /// filesystem access is completely denied unless explicitly configured with roots.
    #[must_use]
    pub fn sandbox(arguments: Vec<String>) -> Self {
        let mut policy = bn_rt::Policy::unrestricted();
        policy.deny_filesystem();
        policy.deny_exec();
        Self {
            arguments,
            clock: ClockKind::System,
            random_state: AtomicU64::new(host_random_seed()),
            policy,
            libraries: provider::Providers::default(),
            hosts: provider::Providers::default(),
        }
    }

    /// Whether the host provides `HOST.FileSystem` at all. A policy that
    /// denies every path still provides it (each operation returns an
    /// `Error`); `without_filesystem` (a notebook kernel) does not.
    #[must_use]
    pub fn provides_filesystem(&self) -> bool {
        self.policy.allows(bn_rt::POLICY_FILESYSTEM)
    }

    /// Creates an environment that denies filesystem capability imports.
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

    /// Narrows the policy from the environment inputs (`BN_FS_POLICY`,
    /// `BN_EXEC_POLICY`, `BN_EXEC_CAPTURE_LIMIT`, `BN_EXEC_TIMEOUT_MS`) through
    /// `get`, read once by the caller; the same parser a compiled artifact runs.
    ///
    /// # Errors
    ///
    /// Returns the malformed input; nothing was applied.
    pub fn narrowed_by_env(
        mut self,
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, bn_rt::PolicyError> {
        self.policy.narrow_from_env(get)?;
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
    pub fn with_library(mut self, name: &'static str, factory: provider::ProviderFactory) -> Self {
        self.libraries.register(name, factory);
        self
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
        }
    }
}

mod support;
use support::host_random_seed;

#[cfg(test)]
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
    pub(crate) async_outputs: Vec<std::sync::Arc<std::sync::Mutex<Vec<u8>>>>,
    pub(crate) host: &'a HostEnv,
    pub(crate) stop_code: Option<i128>,
    pub(crate) unwinding: Option<i128>,
    pub(crate) statics: HashMap<(String, String), Value>,
    pub(crate) class_init: HashMap<String, ClassInit>,
    pub(crate) arc: bn_rt::arc::ArcCore,
    pub(crate) objects: Heap<Instance>,
    pub(crate) memory: Heap<Value>,
    pub(crate) pinned_dispatch: Vec<(Handle, String)>,
    pub(crate) libraries: HashMap<&'static str, Box<dyn provider::Provider>>,
    pub(crate) hosts: HashMap<&'static str, Box<dyn provider::Provider>>,
    pub(crate) debug_hook: Option<DebugHook<'debug>>,
    pub(crate) debug_control: Option<DebugControl<'debug>>,
    pub(crate) emitter: Option<&'debug mut EventEmitter>,
    pub(crate) call_depth: usize,
    pub(crate) ownership_frames: Vec<OwnershipFrame<'a>>,
    pub(crate) frame_pool: FramePool,
    pub(crate) session_bindings: HashMap<SymbolId, Value>,
    pub(crate) session_restored_symbols: IdSet<SymbolId>,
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
            async_outputs: Vec::new(),
            host,
            stop_code: None,
            unwinding: None,
            statics: HashMap::new(),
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
            emitter,
            call_depth: 0,
            ownership_frames: Vec::new(),
            frame_pool: FramePool::default(),
            session_bindings: HashMap::new(),
            session_restored_symbols: IdSet::default(),
            session_captured_symbols: None,
            cancel_flag: None,
        }
    }
}

/// Read-only interpreter event emitted at an executable instruction boundary.
pub(crate) type DebugHook<'a> = &'a mut dyn FnMut(&str, bn_source::Span);

/// Decision returned by an interactive debugger at an instruction boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebugDecision {
    Continue,
    Terminate,
}

/// Read-only value visible to an interactive debugger; an object has its
/// fields and an `[arc]` child.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    pub children: Vec<DebugVariable>,
}

/// What a debugger sees at a pause: the frame's bindings and values, and
/// every live object of the ARC core (`#id`, class and strong count).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DebugView {
    pub variables: Vec<DebugVariable>,
    pub arc: Vec<DebugVariable>,
}

/// Interactive debugger callback. It is invoked before each executable
/// instruction and may block while the client is paused.
pub(crate) type DebugControl<'a> =
    &'a mut dyn FnMut(&str, usize, bn_source::Span, &DebugView) -> DebugDecision;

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
                format!("function '{name}' was not found"),
                default_span(),
            )
        })?;
    // A fresh module copy: the handles it opens end with it (0.6.md,
    // "Isolation and conformance").
    bn_core_copy::run(|| {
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
        Flow::Stop(code) => Ok(Value::Integer(code, IntegerType::Int32)),
    }
}

pub(crate) fn execute_web_handler_with_host(
    module: &Module,
    function: &bn_ir::Function,
    request_address: u64,
    response_address: u64,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
) -> Result<Value, Diagnostic> {
    let mut executor = Executor::new(module, input, output, host, None, None, None);
    let request_id = executor
        .arc
        .register_library(
            std::borrow::Cow::Borrowed("BNWeb.Request"),
            request_address,
            None,
            bn_rt::arc::Site::default(),
        )
        .bits();
    let response_id = executor
        .arc
        .register_library(
            std::borrow::Cow::Borrowed("BNWeb.Response"),
            response_address,
            None,
            bn_rt::arc::Site::default(),
        )
        .bits();
    let arguments = vec![
        Value::LibraryHandle {
            provider: bn_value::shared_string("BNWeb"),
            kind: bn_value::shared_string("Request"),
            id: request_id,
        },
        Value::LibraryHandle {
            provider: bn_value::shared_string("BNWeb"),
            kind: bn_value::shared_string("Response"),
            id: response_id,
        },
    ];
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
    execute_with_host_inner(validated.as_module(), input, output, host, None, None, None)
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
        None,
        None,
        emitter,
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
        Some(debug_hook),
        None,
        None,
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
        None,
        Some(debug_control),
        None,
    )
}

fn execute_with_host_inner<'debug>(
    module: &Module,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    host: &HostEnv,
    debug_hook: Option<DebugHook<'debug>>,
    debug_control: Option<DebugControl<'debug>>,
    emitter: Option<&'debug mut EventEmitter>,
) -> Result<u8, Diagnostic> {
    // Only a host without the provider (`--no-filesystem`, a notebook
    // kernel) fails before Start; a policy that denies every path still
    // binds the capability and each operation returns an Error.
    if !host.provides_filesystem()
        && let Some(span) = module.filesystem_import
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
    let flow = match executor.function(start, Vec::new()) {
        Ok(flow) => flow,
        Err(diag) => {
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
        Flow::Return(Some(Value::Error { code, message, .. })) => Err(runtime_error(
            bn_diag::DiagId::DISPATCH,
            format!("{code}: {message}"),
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
/// executor (`BNWeb` request callbacks).
pub fn run_isolated<R>(
    module: &Module,
    host: &HostEnv,
    f: impl FnOnce(&mut dyn provider::CoreContext) -> R,
) -> R {
    // A fresh module copy, as for an `ASYNC` task.
    bn_core_copy::run(|| {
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

/// # Errors
///
/// Returns `NUMERIC_OVERFLOW` when the count does not fit the integer type.
pub fn integer_from_i128_count(count: i128, span: Span) -> Result<Value, Diagnostic> {
    if !(0..=i128::from(i32::MAX)).contains(&count) {
        return Err(integer_overflow(span));
    }
    Ok(Value::Integer(count, IntegerType::Int32))
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn runtime_error(id: bn_diag::DiagId, message: impl Into<String>, span: Span) -> Diagnostic {
    let message = message.into();
    // Only identities with one free-text fact (`message`, `detail`,
    // `operation`, …); typed identities have their own constructors
    // (`name_not_found`, `index_out_of_bounds`, `type_mismatch`).
    let arguments = match id.argument_schema() {
        [only] => vec![(only.name.into(), message.into())],
        schema => unreachable!(
            "{} needs its typed constructor ({} arguments)",
            id.code(),
            schema.len()
        ),
    };
    Diagnostic::structured(
        id,
        arguments,
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("runtime compatibility diagnostic schema")
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn name_not_found(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), name.into().into()),
            ("context".into(), context.into().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn index_out_of_bounds(
    index: impl std::fmt::Display,
    bound: impl std::fmt::Display,
    context: impl std::fmt::Display,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::INDEX_OUT_OF_BOUNDS,
        vec![
            ("index".into(), index.to_string().into()),
            ("bound".into(), bound.to_string().into()),
            ("context".into(), context.to_string().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("index-out-of-bounds diagnostic schema")
}

/// # Panics
///
/// Only if the diagnostic registry schema for this identity is inconsistent (a build error, never a runtime state).
pub fn type_mismatch(
    expected: impl std::fmt::Display,
    actual: impl std::fmt::Display,
    context: impl std::fmt::Display,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::TYPE_MISMATCH,
        vec![
            ("expected".into(), expected.to_string().into()),
            ("actual".into(), actual.to_string().into()),
            ("context".into(), context.to_string().into()),
        ],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("type-mismatch diagnostic schema")
}

fn integer_overflow(span: Span) -> Diagnostic {
    Diagnostic::structured(
        bn_diag::DiagId::NUMERIC_OVERFLOW,
        vec![("operation".into(), "converting a value to INTEGER".into())],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("numeric-overflow diagnostic schema")
}
#[must_use]
pub fn default_span() -> Span {
    Span {
        start: bn_source::Position {
            source_id: bn_source::Position::UNKNOWN_SOURCE,
            revision: bn_source::Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
        end: bn_source::Position {
            source_id: bn_source::Position::UNKNOWN_SOURCE,
            revision: bn_source::Position::UNKNOWN_REVISION,
            offset: 0,
            line: 1,
            column: 1,
        },
    }
}
