//! Calls into native libraries and the handles they allocate and release.

#![allow(
    clippy::wildcard_imports,
    clippy::too_many_lines,
    clippy::needless_return,
    clippy::ignored_unit_patterns,
    clippy::redundant_closure
)]
use super::*;

/// Moves `diagnostic` and its labels to `span`, the program's call.
pub(super) fn relocate(diagnostic: &mut Diagnostic, span: Span) {
    diagnostic.span = span;
    if let Some(structured) = &mut diagnostic.structured {
        for label in &mut structured.labels {
            label.span = span;
        }
    }
}

impl<'a> Executor<'a, '_> {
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
        let libraries: Vec<std::borrow::Cow<'static, str>> =
            self.libraries.keys().cloned().collect();
        for library in libraries {
            let mut provider = self.libraries.remove(library.as_ref()).unwrap_or_else(|| {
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
        let libraries: Vec<std::borrow::Cow<'static, str>> =
            self.libraries.keys().cloned().collect();
        for library in libraries {
            let Some(mut provider) = self.libraries.remove(library.as_ref()) else {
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
}
