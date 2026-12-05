//! The seam through which the executor files below `functions` run a
//! function. A call, the initialisation of a class and the destruction of an
//! object re-enter the interpreter here; they depend on this trait, which
//! `functions` implements, so no file depends on the file that calls it.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) trait FunctionExecution<'a> {
    /// Runs `function` with `arguments` and returns how its body ended.
    ///
    /// # Errors
    ///
    /// The diagnostic of the first instruction that fails.
    fn function(
        &mut self,
        function: &'a Function,
        arguments: Vec<Value>,
    ) -> Result<Flow, Diagnostic>;
}
