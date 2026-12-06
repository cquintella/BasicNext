// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! What an interactive debugger (`bni dap`) sees and decides: the hooks
//! the executor calls, the views of a frame, and the frames a runtime
//! error leaves.

use bn_diag::Diagnostic;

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
/// deeper frame is not copied (DEC-71; ide-tooling.md).
pub const DEBUG_TRAP_FRAMES: usize = 200;

/// Called once when a runtime error is about to end a debugged program,
/// before it ends, with the error and the frames it left (at most
/// [`DEBUG_TRAP_FRAMES`], innermost first). It may block, as a paused
/// debugger does.
pub(crate) type DebugTrap<'a> = &'a mut dyn FnMut(&Diagnostic, &[DebugTrapFrame]);
