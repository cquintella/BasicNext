// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What an interactive debugger (`bni dap`) sees and decides: the hooks
//! the executor calls, the views of a frame, and the frames a runtime
//! error leaves.

use crate::KeptBindings;
use bn_diag::Diagnostic;
use bn_ir::watch::{OperationType, Watch};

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

/// The value of a debugger's expression.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DebugAnswer {
    /// As a variable is shown, with its type.
    pub shown: String,
    /// As `PRINT` writes it; an object, as it is shown.
    pub printed: String,
    /// The value of a `BOOLEAN`.
    pub truth: Option<bool>,
}

/// The program at an instruction boundary: what a debugger may ask before it
/// decides. Nothing is copied until it asks, and asking runs no code of the
/// program.
pub trait DebugPause {
    /// The bindings of the frame and the live objects.
    fn view(&self) -> DebugView;

    /// The bindings alone, to be shown later or never.
    fn bindings(&self) -> KeptBindings;

    /// Whether the instruction may wait for something outside this run: an
    /// `AWAIT`, an `INPUT`, a call to a library or to `HOST`.
    fn may_wait(&self) -> bool;

    /// The value of `watch` in the frame; `operation` is the typing rule of
    /// the operators, which the frontend owns.
    ///
    /// # Errors
    ///
    /// Returns the diagnostic the same expression gives in the program: an
    /// overflow, an index out of bounds, a name the frame does not hold.
    fn evaluate(&self, watch: &Watch, operation: OperationType) -> Result<DebugAnswer, Diagnostic>;
}

/// Interactive debugger callback. It is invoked before each executable
/// instruction and may block while the client is paused.
pub(crate) type DebugControl<'a> =
    &'a mut dyn FnMut(&str, usize, bn_source::Span, &dyn DebugPause) -> DebugDecision;

/// The callback of a caller that reads the view at every instruction and asks
/// for no expression.
pub(crate) type DebugViewControl<'a> =
    &'a mut dyn FnMut(&str, usize, bn_source::Span, &DebugView) -> DebugDecision;

/// One frame a runtime error left, as it was when the error left it: its
/// function, call depth, the statement that failed or the call that led
/// to the failure, and its bindings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DebugTrapFrame {
    pub function: String,
    pub depth: usize,
    pub span: bn_source::Span,
    pub view: DebugView,
}

/// Frames a runtime error keeps for a debugger, the innermost first; a
/// deeper frame is not copied (ide-tooling.md).
pub const DEBUG_TRAP_FRAMES: usize = 200;

/// Called once when a runtime error is about to end a debugged program,
/// before it ends, with the error and the frames it left (at most
/// [`DEBUG_TRAP_FRAMES`], innermost first). It may block, as a paused
/// debugger does.
pub(crate) type DebugTrap<'a> = &'a mut dyn FnMut(&Diagnostic, &[DebugTrapFrame]);

/// Tells whether the statement at a span can name a binding: the IR keeps the
/// slot of a binding after its block, and the frontend knows the block.
pub(crate) type BindingReach<'a> = &'a dyn Fn(bn_ir::SymbolId, bn_source::Span) -> bool;

/// The debugger of a program, which its [`crate::HostEnv`] carries to every
/// run the program starts: an `ASYNC` task, a task of a library's queue, a
/// handler, a callback.
pub trait Debugger: Send + Sync {
    /// Watches the run of `function` that starts on this thread, until the
    /// result is dropped. It may block.
    fn begin(&self, function: &str) -> Box<dyn DebugRun>;
}

/// One run of the program's code under a debugger.
pub trait DebugRun {
    /// The run comes to the instruction at `span`; it may block, as a paused
    /// debugger does.
    fn arrive(
        &self,
        function: &str,
        depth: usize,
        span: bn_source::Span,
        pause: &dyn DebugPause,
    ) -> DebugDecision;

    /// `error` is about to end the run and left `frames`, as for [`DebugTrap`].
    fn fails(&self, error: &Diagnostic, frames: &[DebugTrapFrame]);

    /// Whether the statement at `span` can name `symbol`.
    fn reaches(&self, symbol: bn_ir::SymbolId, span: bn_source::Span) -> bool;
}

/// Runs `f` on a fresh executor of `module`, for the run of `function` that a
/// task or a callback is, under the debugger of `host` when it has one.
pub(crate) fn on_isolated_executor<'a, R>(
    module: &'a bn_ir::ValidatedModule,
    function: &str,
    input: &'a mut dyn std::io::BufRead,
    output: &'a mut dyn std::io::Write,
    host: &'a crate::HostEnv,
    f: impl FnOnce(&mut crate::Executor<'a, '_>) -> Result<R, Diagnostic>,
) -> Result<R, Diagnostic> {
    let Some(debugger) = &host.debugger else {
        let mut executor = crate::Executor::new(module, input, output, host, None, None, None);
        return f(&mut executor);
    };
    let run = debugger.begin(function);
    let mut control = |function: &str, depth, span, pause: &dyn DebugPause| {
        run.arrive(function, depth, span, pause)
    };
    let mut trap = |error: &Diagnostic, frames: &[DebugTrapFrame]| run.fails(error, frames);
    let reach = |symbol, span| run.reaches(symbol, span);
    let mut executor =
        crate::Executor::new(module, input, output, host, None, Some(&mut control), None);
    executor.debug_reach = Some(&reach);
    executor.debug_trap = Some(&mut trap);
    f(&mut executor).inspect_err(|error| executor.trap(error))
}

/// Who watches a run: a read-only hook, a debugger's control and trap, a
/// tracer.
pub(crate) struct Observers<'debug> {
    pub(crate) hook: Option<DebugHook<'debug>>,
    pub(crate) control: Option<DebugControl<'debug>>,
    pub(crate) emitter: Option<&'debug mut crate::EventEmitter>,
    pub(crate) trap: Option<DebugTrap<'debug>>,
    /// Which bindings the debugger is shown; all of them without it.
    pub(crate) reach: Option<BindingReach<'debug>>,
}
