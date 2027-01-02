// Basic Next interactive session execution runtime (Cluster B)
// Preserves interpreter memory, ARC heap, and providers state between turns
// with transactional rollback on runtime errors (W1–W5).

use crate::executor::FunctionExecution;
use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bn_diag::Diagnostic;
use bn_ir::{SymbolId, ValidatedModule};
use bn_runtime::Heap;
use bn_value::{Handle, Value};

use crate::{
    ClassInit, Executor, Flow, FramePool, HostEnv, Instance, runtime_error, stack_address,
    stack_budget,
};

/// Result of an executed interactive submission.
#[derive(Debug)]
pub struct ExecutionResult {
    pub exit_code: u8,
    pub returned_value: Option<Value>,
    pub updated_variables: BTreeMap<String, Value>,
    /// For each variable the turn declared with a computed dimension, the
    /// dimensions of each such vector of its type, evaluated.
    pub declared_dimensions: BTreeMap<String, Vec<Vec<usize>>>,
}

/// What a turn leaves in the locals of the session entry.
#[derive(Debug, Default)]
pub(crate) struct Captured {
    pub(crate) symbols: HashMap<SymbolId, Value>,
    /// The dimensions each local declares its vectors with, evaluated.
    pub(crate) dimensions: HashMap<SymbolId, Vec<Vec<usize>>>,
}

/// Snapshot of live ARC references and allocations for the `:arc` command.
#[derive(Clone, Debug)]
pub struct ArcInspection {
    pub live_objects: Vec<bn_rt::arc::ObjectInfo>,
    pub total_live_objects: usize,
    pub live_memory_allocations: usize,
    pub live_instances: usize,
}

/// Transactional persistent state of an interactive session.
#[derive(Clone, Debug, Default)]
pub(crate) struct SessionState {
    pub(crate) statics: crate::static_table::StaticTable,
    pub(crate) class_init: HashMap<String, ClassInit>,
    pub(crate) arc: bn_rt::arc::ArcCore,
    pub(crate) objects: Heap<Instance>,
    pub(crate) memory: Heap<Value>,
    pub(crate) pinned_dispatch: Vec<(Handle, String)>,
    pub(crate) variable_values: BTreeMap<String, Value>,
    /// Values the session dropped (a variable redefined or released); the
    /// next turn releases them before it runs.
    pub(crate) pending_release: Vec<Value>,
}

/// Persistent interpreter execution session holding memory and providers across turns.
pub struct InteractiveSession {
    host: HostEnv,
    state: SessionState,
    libraries: crate::provider::ProviderSet,
    hosts: crate::provider::ProviderSet,
    cancel_flag: Arc<AtomicBool>,
}

impl std::fmt::Debug for InteractiveSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InteractiveSession")
            .field("host", &self.host)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

struct KeyboardTurnGuard;

impl Drop for KeyboardTurnGuard {
    fn drop(&mut self) {
        bn_rt::keyboard_abi::restore_process_keyboard();
    }
}

impl InteractiveSession {
    /// Creates a fresh interactive session with initialized host capabilities.
    #[must_use]
    pub fn new(host: HostEnv) -> Self {
        let libraries = host.libraries.instantiate();
        let hosts = host.hosts.instantiate();
        Self {
            host,
            state: SessionState::default(),
            libraries,
            hosts,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Read-only reference to the session's active host environment.
    #[must_use]
    pub const fn host(&self) -> &HostEnv {
        &self.host
    }

    pub(crate) const fn host_env_mut(&mut self) -> &mut HostEnv {
        &mut self.host
    }

    /// Registers the provider of a library loaded after the session began (a
    /// dynamic provider a later turn imports): the host keeps its factory, so
    /// [`Self::reset`] restores it, and the session holds an instance from
    /// the next turn on. A library already held keeps its instance and state.
    pub fn register_library(
        &mut self,
        name: impl Into<std::borrow::Cow<'static, str>>,
        factory: crate::provider::ProviderFactory,
    ) {
        let name = name.into();
        if !self.libraries.contains_key(&name) {
            self.libraries.insert(name.clone(), factory());
        }
        self.host.register_library(name, factory);
    }

    /// Makes `EPRINT` write to `stream` from now on; returns the stream it
    /// wrote to before.
    pub fn replace_error_stream(
        &mut self,
        stream: crate::error_stream::ErrorStream,
    ) -> crate::error_stream::ErrorStream {
        std::mem::replace(&mut self.host.error_stream, stream)
    }

    /// Handle to the atomic cancellation flag (set by signal handlers on Ctrl-C).
    #[must_use]
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_flag)
    }

    /// Requests immediate cancellation of the currently executing turn.
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    /// Resets all accumulated variables, heap allocations, and ARC objects.
    pub fn reset(&mut self) {
        self.state = SessionState::default();
        self.libraries = self.host.libraries.instantiate();
        self.hosts = self.host.hosts.instantiate();
        self.cancel_flag.store(false, Ordering::Relaxed);
    }

    /// Current live variable bindings in the session (name -> current Value).
    #[must_use]
    pub const fn variables(&self) -> &BTreeMap<String, Value> {
        &self.state.variable_values
    }

    /// Drops a variable the session owns: its value is released before the
    /// next turn runs (ide-tooling.md, "Interactive sessions").
    pub fn remove_variable(&mut self, name: &str) {
        if let Some(value) = self.state.variable_values.remove(name) {
            self.state.pending_release.push(value);
        }
    }

    /// The carried variables and `STATIC` fields whose value reaches an object
    /// of `class`: held itself, or through a field, an element or a pointer
    /// (ide-tooling.md, "Interactive sessions"). Variables come first, in
    /// name order, then fields as `Class.field`.
    #[must_use]
    pub fn holders_of_class(&self, class: &str) -> Vec<String> {
        let mut reach = crate::class_reach::ClassReach::new(&self.state, class);
        let variables = self
            .state
            .variable_values
            .iter()
            .map(|(name, value)| (name.clone(), value));
        variables
            .chain(self.state.statics.named_values())
            .filter(|(_, value)| reach.reaches(value))
            .map(|(name, _)| name)
            .collect()
    }

    /// Forgets a name the session does not own (a block's binding, already
    /// released by its block), without releasing its value.
    pub fn forget_variable(&mut self, name: &str) {
        self.state.variable_values.remove(name);
    }

    /// Inspects live ARC references and allocations in the current session.
    #[must_use]
    pub fn arc_inspection(&self) -> ArcInspection {
        let live_objects = self.state.arc.snapshot();
        let total_live_objects = live_objects.len();
        ArcInspection {
            live_objects,
            total_live_objects,
            live_memory_allocations: self.state.memory.count(),
            live_instances: self.state.objects.count(),
        }
    }

    /// Executes a single validated submission turn with transactional rollback on failure.
    ///
    /// # Errors
    ///
    /// Returns runtime diagnostics on evaluation error or user cancellation.
    #[allow(clippy::too_many_lines)]
    pub fn execute_submission(
        &mut self,
        validated: &ValidatedModule,
        variable_symbol_map: &HashMap<String, SymbolId>,
        input: &mut dyn BufRead,
        output: &mut dyn Write,
    ) -> Result<ExecutionResult, Diagnostic> {
        let module = validated.as_module();
        self.host.refuse_unprovided(module)?;

        let start = module.entry().ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::START_NOT_FOUND,
                bn_catalog::text("frontend", "msg.session_start_not_found"),
                bn_source::Span::unknown(),
            )
        })?;

        // 1. Transactional state snapshot
        let backup_state = self.state.clone();

        // 2. Prepare restored symbols
        let mut session_bindings = HashMap::new();
        #[expect(
            clippy::iter_over_hash_type,
            reason = "inserts into and removes from maps by name: the order changes nothing"
        )]
        for (name, symbol_id) in variable_symbol_map {
            if let Some(val) = self.state.variable_values.get(name) {
                session_bindings.insert(*symbol_id, val.clone());
            }
        }
        let session_captured = Captured {
            symbols: session_bindings.clone(),
            dimensions: HashMap::new(),
        };

        // 3. Move session state into Executor
        let policy = self.host.policy_for(module);
        bn_rt::policy::install(&policy);
        let statics = std::mem::take(&mut self.state.statics);
        let class_init = std::mem::take(&mut self.state.class_init);
        let arc = std::mem::take(&mut self.state.arc);
        let objects = std::mem::take(&mut self.state.objects);
        let memory = std::mem::take(&mut self.state.memory);
        let pinned_dispatch = std::mem::take(&mut self.state.pinned_dispatch);
        let libraries = std::mem::take(&mut self.libraries);
        let hosts = std::mem::take(&mut self.hosts);

        let mut executor = Executor {
            text_position: std::cell::RefCell::new(crate::TextPositions::new()),
            module: validated,
            policy,
            stack_base: stack_address(),
            stack_budget: stack_budget(),
            input,
            output,
            async_output: crate::task_output::TaskOutput::default(),
            callback_output: crate::task_output::TaskOutput::default(),
            host: &self.host,
            stop_code: None,
            unwinding: None,
            statics,
            class_init,
            releases: crate::executor::ReleaseQueue::default(),
            arc,
            objects,
            memory,
            pinned_dispatch,
            libraries,
            hosts,
            debug_hook: None,
            debug_control: None,
            debug_trap: None,
            debug_reach: None,
            trap_frames: Vec::new(),
            emitter: None,
            call_depth: 0,
            ownership_frames: Vec::new(),
            frame_pool: FramePool::default(),
            library_call: None,
            stop_in_program: false,
            session_bindings,
            session_captured: Some(session_captured),
            cancel_flag: Some(Arc::clone(&self.cancel_flag)),
            borrowed_callback_handles: HashMap::new(),
        };

        let _keyboard_guard = KeyboardTurnGuard;

        // 4. Release what the session dropped, then run the turn.
        let released = std::mem::take(&mut self.state.pending_release);
        let mut flow_result = Ok(Flow::Return(None));
        for value in released {
            if let Err(diagnostic) = executor.release_value(value, bn_source::Span::unknown()) {
                flow_result = Err(diagnostic);
                break;
            }
        }
        if flow_result.is_ok() {
            flow_result = executor.function(start, Vec::new());
        }
        executor.drain_async_outputs();

        // 5. Restore providers back to session (the keyboard turn guard
        // restores the terminal when this turn ends, on every path).
        self.libraries = executor.libraries;
        self.hosts = executor.hosts;

        // 6. Handle failure with transactional rollback
        let flow = match flow_result {
            Ok(flow) => flow,
            Err(diag) => {
                self.rollback_turn(backup_state, &executor.arc);
                self.cancel_flag.store(false, Ordering::Relaxed);
                return Err(diag);
            }
        };

        let (exit_code, returned_value) = match flow {
            Flow::Return(None | Some(Value::Null)) => (0, None),
            Flow::Return(Some(Value::Integer(code, kind))) => {
                let code_u8 = u8::try_from(code).unwrap_or(0);
                (code_u8, Some(Value::Integer(code, kind)))
            }
            Flow::Stop(code) => {
                let code_u8 = u8::try_from(code).unwrap_or(0);
                (
                    code_u8,
                    Some(Value::Integer(code, bn_types::IntegerType::Int32)),
                )
            }
            Flow::Return(Some(error @ Value::Error { .. })) => {
                self.rollback_turn(backup_state, &executor.arc);
                self.cancel_flag.store(false, Ordering::Relaxed);
                return Err(runtime_error(
                    bn_diag::DiagId::START_ERROR,
                    crate::render::render(&error),
                    start.span,
                ));
            }
            Flow::Return(Some(other)) => (0, Some(other)),
        };

        // 7. Extract updated variable bindings
        let mut captured = executor.session_captured.take().unwrap_or_default();
        let mut updated_variables = BTreeMap::new();
        let mut declared_dimensions = BTreeMap::new();
        #[expect(
            clippy::iter_over_hash_type,
            reason = "inserts into and removes from maps by name: the order changes nothing"
        )]
        for (name, symbol_id) in variable_symbol_map {
            if let Some(val) = captured.symbols.get(symbol_id) {
                updated_variables.insert(name.clone(), val.clone());
                if let Some(dimensions) = captured.dimensions.remove(symbol_id) {
                    declared_dimensions.insert(name.clone(), dimensions);
                }
                self.state.variable_values.insert(name.clone(), val.clone());
            } else {
                self.state.variable_values.remove(name);
            }
        }

        // 8. Commit updated executor state
        self.state.statics = executor.statics;
        self.state.class_init = executor.class_init;
        self.state.arc = executor.arc;
        self.state.objects = executor.objects;
        self.state.memory = executor.memory;
        self.state.pinned_dispatch = executor.pinned_dispatch;
        self.cancel_flag.store(false, Ordering::Relaxed);

        Ok(ExecutionResult {
            exit_code,
            returned_value,
            updated_variables,
            declared_dimensions,
        })
    }

    /// Restores `backup_state` after a failed REPL turn while reconciling
    /// native library handles: newly created handles are destroyed so they do
    /// not leak, and handles already destroyed during the failed turn are
    /// retired in `backup_state.arc` so they cannot be used-after-free.
    fn rollback_turn(&mut self, mut backup_state: SessionState, failed_arc: &bn_rt::arc::ArcCore) {
        let backup_live: std::collections::BTreeSet<u64> = backup_state
            .arc
            .live_library_objects()
            .into_iter()
            .map(|info| info.id.bits())
            .collect();
        let failed_live: std::collections::BTreeSet<u64> = failed_arc
            .live_library_objects()
            .into_iter()
            .map(|info| info.id.bits())
            .collect();
        for bits in &failed_live {
            if !backup_live.contains(bits) {
                let oid = bn_rt::arc::ObjectId::from_bits(*bits);
                if let Some((destructor, payload)) = failed_arc.end_library_object(oid) {
                    bn_rt::ffi_boundary_abi::completes(|| {
                        bn_rt::trap_abi::taking_down(|| {
                            bn_abi::run_library_destructor(destructor, payload);
                        });
                    });
                }
            }
        }
        let site = bn_rt::arc::Site::default();
        for info in backup_state.arc.live_library_objects() {
            if !failed_live.contains(&info.id.bits()) {
                for _ in 0..info.strong {
                    if let Ok(true) = backup_state.arc.release(info.id, site) {
                        let _ = backup_state.arc.finish_destroy(info.id);
                    }
                }
            }
        }
        self.state = backup_state;
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod session_tests;
