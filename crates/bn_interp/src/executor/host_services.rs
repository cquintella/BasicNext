//! The `CoreContext` the interpreter hands to native providers.

#![allow(
    clippy::wildcard_imports,
    clippy::too_many_lines,
    clippy::needless_return,
    clippy::ignored_unit_patterns,
    clippy::redundant_closure
)]
use super::*;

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

    fn called_member(&self) -> Option<String> {
        let program: &Module = self.module;
        program.library_body_name(program.functions.get(self.library_call?.0)?)
    }

    fn async_library_origin(&self, task: &str, span: Span) -> Option<(usize, Span)> {
        let index =
            self.module.functions.iter().position(|function| {
                function.name == task && self.module.is_library_body(function)
            })?;
        self.library_call.or(Some((index, span)))
    }

    fn module(&self) -> &ValidatedModule {
        self.module
    }

    fn host(&self) -> &HostEnv {
        self.host
    }

    fn policy(&self) -> &bn_rt::Policy {
        &self.policy
    }

    fn register_async_output(&mut self) -> crate::task_output::TaskOutput {
        self.async_output.clone()
    }

    fn register_callback_output(&mut self) -> crate::task_output::TaskOutput {
        self.callback_output.clone()
    }

    fn forward_callback_output(&mut self) {
        let taken = self.callback_output.take();
        self.forward_output(taken);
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
        self.libraries
            .insert(std::borrow::Cow::Borrowed(library), provider);
    }
}
