//! Method dispatch: finding the callee for a receiver.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl<'a> Executor<'a, '_> {
    /// The module's callees, resolved on the first call (`bn_ir::callee`).
    pub(crate) fn callees(&self) -> &'a bn_ir::callee::CalleeTable {
        self.module.callees()
    }

    /// The function a call of `id` runs: for a method, the one the
    /// receiver's runtime class (or the class a lifecycle call pinned) has.
    pub(crate) fn dispatch_index(
        &self,
        callees: &bn_ir::callee::CalleeTable,
        id: bn_ir::callee::FunctionId,
        method: Option<&str>,
        arguments: &[Value],
    ) -> usize {
        method
            .and_then(|method| self.receiver_method(callees, method, arguments))
            .map_or(id.index(), bn_ir::callee::FunctionId::index)
    }

    /// The function `method` names for the object the call receives.
    pub(crate) fn receiver_method(
        &self,
        callees: &bn_ir::callee::CalleeTable,
        method: &str,
        arguments: &[Value],
    ) -> Option<bn_ir::callee::FunctionId> {
        let Some(Value::Object { handle, class }) = arguments.first() else {
            return None;
        };
        let runtime_class = self.running_class(*handle).unwrap_or(class);
        callees.method(self.module, runtime_class, method)
    }

    /// The class the object at `handle` runs as while a constructor, a
    /// destructor or its field initialisers run on it.
    fn running_class(&self, handle: Handle) -> Option<&str> {
        self.pinned_dispatch
            .iter()
            .rev()
            .find(|(pinned, _)| *pinned == handle)
            .map(|(_, class)| class.as_str())
    }

    /// `value` with the class it runs as, when that is not its own: what `IS`
    /// tests.
    pub(crate) fn as_it_runs(&self, value: &Value) -> Option<Value> {
        let Value::Object { handle, .. } = value else {
            return None;
        };
        self.running_class(*handle).map(|class| Value::Object {
            handle: *handle,
            class: shared_string(class),
        })
    }

    /// `RunAs`: the constructor that runs on `object` gives it `class`.
    pub(crate) fn run_as(&mut self, object: &Value, class: &str) {
        if let Value::Object { handle, .. } = object
            && let Some((_, running)) = self
                .pinned_dispatch
                .iter_mut()
                .rev()
                .find(|(pinned, _)| pinned == handle)
        {
            class.clone_into(running);
        }
    }

    /// What `method` of the library class `kind` that `provider` serves is:
    /// a member written in BN (its function index), a native member (its
    /// descriptor id), or neither.
    pub(crate) fn library_handle_method(
        &self,
        provider: &str,
        kind: &str,
        method: &str,
    ) -> LibraryMethod {
        let Some(module) = self
            .module
            .library_modules
            .iter()
            .find_map(|(id, name)| (name == provider).then_some(*id))
        else {
            return LibraryMethod::Missing;
        };
        let symbol = format!(
            "{}{}.{kind}.{method}",
            bn_ir::names::MODULE_PREFIX,
            module.0
        );
        if let Some(index) = self
            .module
            .functions
            .iter()
            .position(|function| function.name == symbol)
        {
            return LibraryMethod::Body(index);
        }
        let member = format!("{kind}.{method}");
        match self.module.library_bindings.get(&module) {
            Some(table) if table.member(&member).is_some() => {
                LibraryMethod::Native(table.member_id(&member))
            }
            _ => LibraryMethod::Missing,
        }
    }

    /// Splits a library type into (library name, class): `#3.Box` →
    /// (`"Lib"`, `"Box"`) when the IR says module 3 provides `Lib`.
    pub(crate) fn library_type<'n>(&self, name: &'n str) -> Option<(&'a str, &'n str)> {
        let rest = name.strip_prefix(bn_ir::names::MODULE_PREFIX)?;
        let (module, member) = rest.split_once('.')?;
        let program: &'a Module = self.module;
        let library = program.standard_library_of(ModuleId(module.parse().ok()?))?;
        Some((library, member))
    }
}

/// What a library class's method reached through an interface is.
pub(crate) enum LibraryMethod {
    /// A member written in BN: the index of its function.
    Body(usize),
    /// A native member: its descriptor id, if the descriptor numbers it.
    Native(Option<u16>),
    /// The class has no such member.
    Missing,
}
