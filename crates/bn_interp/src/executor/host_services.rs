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

    fn module(&self) -> &Module {
        self.module
    }

    fn host(&self) -> &HostEnv {
        self.host
    }

    fn register_async_output(&mut self) -> std::sync::Arc<std::sync::Mutex<Vec<u8>>> {
        let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        self.async_outputs.push(std::sync::Arc::clone(&sink));
        sink
    }

    fn flush_async_outputs(&mut self) {
        self.drain_async_outputs();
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
