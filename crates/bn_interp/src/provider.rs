// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The seam between the language core and everything the core does not
//! implement itself: HOST capabilities and `BN*` library
//! modules. The core routes a callee to a provider and hands it a
//! [`CoreContext`]; the provider owns its own resources and never sees the
//! `Executor`.

use std::borrow::Cow;
use std::io::Write;
use std::{collections::HashMap, sync::Arc};

use bn_diag::Diagnostic;
use bn_source::Span;
use bn_value::Value;

use bn_ir::ValidatedModule;

use crate::HostEnv;
use bn_runtime::{Handle, Heap};

/// What a provider may ask of the core while serving a call. Grows only when
/// a migrated provider needs it, so providers stay outside the core.
pub trait CoreContext {
    /// Pointer regions (`NEW T[n]`), for providers that read vectors by handle.
    fn memory(&self) -> &Heap<Value>;

    /// Mutable regions, for providers that copy results into a caller's
    /// buffer.
    fn memory_mut(&mut self) -> &mut Heap<Value>;

    /// Calls a BN function by its IR name (library callbacks, async tasks).
    ///
    /// # Errors
    ///
    /// Propagates the callee's runtime diagnostic.
    fn call_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic>;

    /// Calls another library through the same contract a BN program uses
    /// (one library writing through another's logger).
    ///
    /// # Errors
    ///
    /// Propagates the library's runtime diagnostic.
    fn library_call(
        &mut self,
        library: &'static str,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic>;

    /// The program's standard output (console transports, `PRINT` parity).
    fn output(&mut self) -> &mut dyn std::io::Write;

    /// The program's standard output and ARC core together, for library calls
    /// that need both without overlapping borrows.
    fn output_and_arc(&mut self) -> (&mut dyn std::io::Write, &mut bn_rt::arc::ArcCore);

    /// The library member written in BN the program called and the run is
    /// inside, as a stop names it (error.md; BDFL decision, 2026-12-26);
    /// `None` when the program calls the native member itself.
    fn called_member(&self) -> Option<String> {
        None
    }

    /// The validated IR being executed (import facts such as
    /// `filesystem_import`).
    fn module(&self) -> &ValidatedModule;

    /// The host environment (policy view).
    fn host(&self) -> &HostEnv;

    /// The policy the program runs under: the host's, narrowed to the
    /// program's capability ceiling. Every library call carries this one.
    fn policy(&self) -> &bn_rt::Policy;

    /// Allocates an ordinary object of `class` in the core heap, for
    /// libraries whose classes are core objects with provider-side state.
    ///
    /// # Errors
    ///
    /// Propagates the heap's allocation diagnostic.
    fn allocate_object(&mut self, class: &str, span: Span) -> Result<Value, Diagnostic>;

    /// `NEW <class>()` on another library (one library creating a value of
    /// another for its own work). `None` = no such provider or class.
    fn library_allocate(
        &mut self,
        library: &'static str,
        class: &str,
        span: Span,
    ) -> Option<Result<Value, Diagnostic>>;

    /// `RELEASE` of a handle owned by any library. `None` = no library claims
    /// the value.
    fn library_release(&mut self, value: &Value, span: Span) -> Option<Result<(), Diagnostic>>;

    /// Removes a library's provider from the registry (`None` = absent or
    /// currently executing). Paired with [`CoreContext::library_insert`]: a
    /// provider that must stay reachable while BN code it invoked runs in this
    /// same executor parks its state here first,
    /// and a library seeding an isolated executor edits it
    /// through this pair.
    fn library_take(&mut self, library: &'static str) -> Option<Box<dyn Provider>>;

    /// Puts a provider (back) into the registry under `library`.
    fn library_insert(&mut self, library: &'static str, provider: Box<dyn Provider>);

    /// The buffer that keeps what `ASYNC` tasks write until an `AWAIT`
    /// forwards it or the program ends.
    fn register_async_output(&mut self) -> crate::task_output::TaskOutput;
    /// Origin retained by a task whose body belongs to a library.
    fn async_library_origin(&self, _task: &str, _span: Span) -> Option<(usize, Span)> {
        None
    }

    /// The buffer that takes what a function a library runs (a server
    /// handler) writes; the end of the library call forwards it.
    fn register_callback_output(&mut self) -> crate::task_output::TaskOutput;

    /// Forwards what callbacks wrote; the output of tasks stays held.
    fn forward_callback_output(&mut self) {}
}

/// One HOST capability or one `BN*` library, as seen by the core.
/// The host a retain or release hook may use. The policy is the program's ceiling.
pub struct HookHost<'a> {
    /// Where a hook's context writes.
    pub output: &'a mut dyn Write,
    /// The policy ceiling of the program.
    pub policy: bn_rt::Policy,
    /// The program's table of files the library holds open.
    pub files: crate::LibraryFiles,
}

impl std::fmt::Debug for HookHost<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("HookHost").finish_non_exhaustive()
    }
}

/// The two hooks of a descriptor `handle` record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandleHook {
    /// One more binding holds the handle.
    Retain,
    /// One binding fewer holds it; the last release destroys it.
    Release,
}

pub trait Provider: Send {
    /// Returns a stateless `NativeProvider` handle when this provider dispatches
    /// without mutable state, avoiding `libraries.remove`/`insert`.
    fn as_native(&self) -> Option<crate::native_provider::NativeProvider> {
        None
    }

    /// Serves `member` — the callee with its `#<module>.` prefix removed
    /// (`BNAbiShapes.Scale`, `BNAbiShapes.Counter.Get`) — for this provider's module.
    ///
    /// # Errors
    ///
    /// Returns the runtime diagnostic the call produces.
    fn call(
        &mut self,
        core: &mut dyn CoreContext,
        member: &str,
        arguments: Vec<Value>,
        span: Span,
    ) -> Result<Value, Diagnostic>;

    /// Direct slice-based invocation with optional numeric member index.
    /// Default implementation allocates `arguments.to_vec()` and delegates to [`Self::call`].
    ///
    /// # Errors
    ///
    /// Returns the runtime diagnostic the call produces.
    fn call_slice(
        &mut self,
        core: &mut dyn CoreContext,
        _member_id: Option<u16>,
        member: &str,
        arguments: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.call(core, member, arguments.to_vec(), span)
    }

    /// `NEW <Class>()` for a class this library owns.
    /// `None` = not a provider-owned class; the core allocates an ordinary
    /// object.
    ///
    /// # Errors
    ///
    /// Returns the runtime diagnostic the allocation produces.
    fn allocate(&mut self, _class: &str, _span: Span) -> Option<Result<Value, Diagnostic>> {
        None
    }

    /// `NEW <Class>(arguments)` for a class this library owns, with the
    /// constructor's arguments: a compiled program passes them to the
    /// constructor the descriptor names when it allocates, and its later
    /// `CONSTRUCTOR` call does nothing. The default ignores them and
    /// allocates as [`Provider::allocate`].
    ///
    /// # Errors
    ///
    /// Returns the runtime diagnostic the construction produces.
    fn construct(
        &mut self,
        _core: &mut dyn CoreContext,
        class: &str,
        _arguments: &[Value],
        span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        self.allocate(class, span)
    }

    /// Ends the binding of a handle this library owns (`RELEASE json`).
    /// `None` = not this provider's value.
    ///
    /// # Errors
    ///
    /// Returns `DOUBLE_RELEASE` when the handle was already released.
    fn release(&mut self, _value: &Value, _span: Span) -> Option<Result<(), Diagnostic>> {
        None
    }

    /// One more binding holds a handle this library owns (a copy of a counted
    /// handle). `None` = not this provider's value.
    ///
    /// # Errors
    ///
    /// Returns `USE_AFTER_RELEASE` when the handle was already released.
    fn retain(&mut self, _value: &Value, _span: Span) -> Option<Result<(), Diagnostic>> {
        None
    }

    /// Runs `hook` on the library handle `id`: the hook a `handle` record of
    /// this library's binding descriptor names `symbol`. A library may count
    /// by the symbol (the native function itself) or by the hook.
    /// `Some(false)` = this library no longer holds `id`; `None` = this
    /// library serves no such hook.
    fn handle_hook(&mut self, _hook: HandleHook, _symbol: &str, _id: u64) -> Option<bool> {
        None
    }

    /// As [`Self::handle_hook`], with the program's output and policy. A hook
    /// that only counts ignores `host`. `Some(false)` means the library no
    /// longer holds `id`.
    fn handle_hook_hosted(
        &mut self,
        hook: HandleHook,
        symbol: &str,
        id: u64,
        host: HookHost<'_>,
    ) -> Option<bool> {
        let _ = host;
        self.handle_hook(hook, symbol, id)
    }

    /// Releases every resource still held (program end, worker teardown).
    fn close_all(&mut self) {}

    /// Executes an asynchronous task submission (`Queue.Async`). `None` falls
    /// back to `call`.
    fn call_async(
        &mut self,
        _core: &mut dyn CoreContext,
        _queue: &Value,
        _task: &str,
        _arguments: Vec<Value>,
        _span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        None
    }

    /// Awaits a dispatch ticket (`AWAIT` / `Ticket.Wait`). `None` falls back to
    /// `call`.
    fn call_await(
        &mut self,
        _core: &mut dyn CoreContext,
        _ticket: &Value,
        _timeout: &Value,
        _ty: &bn_types::Type,
        _span: Span,
    ) -> Option<Result<Value, Diagnostic>> {
        None
    }

    /// The core destroyed the object at `handle`; a provider keyed by object
    /// handle drops its side state here.
    fn object_destroyed(&mut self, _handle: Handle) {}

    /// Downcast hook for a library that must reach its own concrete state
    /// through [`CoreContext::library_mut`]. `None` = not offered.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
}

/// Builds a fresh provider for one execution. Every `Executor` (including a
/// forked dispatch worker) gets its own instance, so provider state is never
/// shared between executions.
pub type ProviderFactory = Arc<dyn Fn() -> Box<dyn Provider> + Send + Sync>;

/// Providers registered on a `HostEnv`: one registry for external libraries,
/// keyed by module name (for example `"BNAbiShapes"`), and a separate one for `HOST`
/// capabilities, keyed by the segment after `HOST.` (`"Net"`). Absent =
/// "provider unavailable" `Error` at call time, never a language error.
#[derive(Clone, Default)]
pub struct Providers {
    factories: HashMap<Cow<'static, str>, ProviderFactory>,
    /// The interface hash of each library linked into the binary.
    linked: HashMap<Cow<'static, str>, [u8; 32]>,
}

impl std::fmt::Debug for Providers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Providers")
            .field("names", &self.factories.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Providers {
    pub fn register(&mut self, name: impl Into<Cow<'static, str>>, factory: ProviderFactory) {
        let name = name.into();
        self.linked.remove(&name);
        self.factories.insert(name, factory);
    }

    /// Registers a native library linked into the binary, with the hash of the
    /// interface it was built for. It finds a member by its place in its own
    /// descriptor, so a program is held to that interface before it starts.
    pub fn register_linked(
        &mut self,
        name: impl Into<Cow<'static, str>>,
        interface_hash: [u8; 32],
        factory: ProviderFactory,
    ) {
        let name = name.into();
        self.factories.insert(name.clone(), factory);
        self.linked.insert(name, interface_hash);
    }

    /// The interface hash of `name`, when it is linked into the binary.
    #[must_use]
    pub fn linked_interface(&self, name: &str) -> Option<[u8; 32]> {
        self.linked.get(name).copied()
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.factories.contains_key(name)
    }

    #[must_use]
    pub fn instantiate(&self) -> ProviderSet {
        ProviderSet(
            self.factories
                .iter()
                .map(|(name, factory)| (name.clone(), factory()))
                .collect(),
        )
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.factories.is_empty()
    }
}

/// The providers one interpreter, session or worker holds. Dropping the set
/// closes each provider ([`Provider::close_all`]): resources a program still
/// holds are released at program end, worker teardown and session reset.
#[derive(Default)]
pub struct ProviderSet(HashMap<Cow<'static, str>, Box<dyn Provider>>);

impl std::fmt::Debug for ProviderSet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(self.0.keys()).finish()
    }
}

impl std::ops::Deref for ProviderSet {
    type Target = HashMap<Cow<'static, str>, Box<dyn Provider>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ProviderSet {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for ProviderSet {
    fn drop(&mut self) {
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each provider closes only what it holds: the order changes nothing"
        )]
        for provider in self.0.values_mut() {
            provider.close_all();
        }
    }
}

#[cfg(test)]
#[path = "provider_set_tests.rs"]
mod provider_set_tests;
