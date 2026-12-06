//! Execution observation: which instructions the debugger and the event emitter see.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

/// The function constant of a `$stopping` check, which the lowering emits
/// right after a call that may stop.
pub(super) fn is_stop_check(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Constant {
            value: bn_ir::Constant::Function(name),
            ..
        } if name == bn_ir::names::STOPPING
    )
}

fn instruction_kind_name(instruction: &Instruction) -> &'static str {
    match instruction {
        Instruction::Constant { .. } => "Constant",
        Instruction::Default { .. } => "Default",
        Instruction::Phi { .. } => "Phi",
        Instruction::Load { .. } => "Load",
        Instruction::Retain { .. } => "Retain",
        Instruction::Take { .. } => "Take",
        Instruction::TakeMember { .. } => "TakeMember",
        Instruction::EndBinding { .. } => "EndBinding",
        Instruction::Store { .. } => "Store",
        Instruction::Copy { .. } => "Copy",
        Instruction::Unary { .. } => "Unary",
        Instruction::Binary { .. } => "Binary",
        Instruction::Cast { .. } => "Cast",
        Instruction::Call { .. } => "Call",
        Instruction::DispatchSubmit { .. } => "DispatchSubmit",
        Instruction::DispatchAwait { .. } => "DispatchAwait",
        Instruction::Input { .. } => "Input",
        Instruction::Vector { .. } => "Vector",
        Instruction::Index { .. } => "Index",
        Instruction::Member { .. } => "Member",
        Instruction::SetIndex { .. } => "SetIndex",
        Instruction::SetMemberIndex { .. } => "SetMemberIndex",
        Instruction::SetFieldIndex { .. } => "SetFieldIndex",
        Instruction::SetStaticIndex { .. } => "SetStaticIndex",
        Instruction::Length { .. } => "Length",
        Instruction::SizeOf { .. } => "SizeOf",
        Instruction::Print { .. } => "Print",
        Instruction::ClearScreen { .. } => "ClearScreen",
        Instruction::Beep { .. } => "Beep",
        Instruction::Allocate { .. } => "Allocate",
        Instruction::Release { .. } => "Release",
        Instruction::SetMember { .. } => "SetMember",
        Instruction::SetField { .. } => "SetField",
        Instruction::EnsureClass { .. } => "EnsureClass",
        Instruction::LoadStatic { .. } => "LoadStatic",
        Instruction::StoreStatic { .. } => "StoreStatic",
    }
}

impl Executor<'_, '_> {
    /// Whether a debugger hook, a tracer, a debug controller or a cancel flag
    /// watches this run.
    pub(crate) const fn is_observed(&self) -> bool {
        self.debug_hook.is_some()
            || self.emitter.is_some()
            || self.debug_control.is_some()
            || self.cancel_flag.is_some()
    }

    /// Reports `instruction` to whoever watches the run, before it executes:
    /// the debugger hook, the tracer, the cancel flag and the debug
    /// controller, in that order.
    #[cold]
    pub(super) fn observe(
        &mut self,
        function: &Function,
        instruction: &Instruction,
        symbols: &IdMap<SymbolId, Value>,
        values: &ValueSlots,
    ) -> Result<(), Diagnostic> {
        if let Some(hook) = self.debug_hook.as_deref_mut() {
            hook(&function.name, instruction.span());
        }
        if let Some(emitter) = self.emitter.as_deref_mut() {
            emitter.check_line_change(instruction.span(), self.call_depth);
            emitter.emit(&Event::Statement {
                stmt_kind: instruction_kind_name(instruction).to_string(),
                depth: self.call_depth,
                span: instruction.span(),
            });
        }
        if let Some(cancel) = &self.cancel_flag
            && cancel.load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(runtime_error(
                bn_diag::DiagId::DEBUG_TERMINATED,
                bn_catalog::text("frontend", "msg.session_cancelled"),
                instruction.span(),
            ));
        }
        let view = self
            .debug_control
            .is_some()
            .then(|| self.debug_view(function, symbols, values));
        if let (Some(control), Some(view)) = (self.debug_control.as_deref_mut(), view)
            && control(&function.name, self.call_depth, instruction.span(), &view)
                == DebugDecision::Terminate
        {
            return Err(runtime_error(
                bn_diag::DiagId::DEBUG_TERMINATED,
                "execution terminated by debugger",
                instruction.span(),
            ));
        }
        Ok(())
    }

    /// Keeps `function`'s frame as `error` leaves it, when a debugger trap
    /// watches the run: its bindings are those the frame holds at the
    /// failure, since nothing runs between the failure and here. At most
    /// [`DEBUG_TRAP_FRAMES`] frames are kept, the innermost first; an end the
    /// debugger asked for is not kept.
    #[cold]
    pub(super) fn keep_trap_frame(
        &mut self,
        function: &Function,
        span: bn_source::Span,
        symbols: &IdMap<SymbolId, Value>,
        values: &ValueSlots,
        error: &Diagnostic,
    ) {
        if self.debug_trap.is_none()
            || self.trap_frames.len() >= crate::DEBUG_TRAP_FRAMES
            || error.code == bn_diag::DiagId::DEBUG_TERMINATED.code()
        {
            return;
        }
        let view = self.debug_view(function, symbols, values);
        self.trap_frames.push(crate::DebugTrapFrame {
            function: function.name.clone(),
            depth: self.call_depth,
            span,
            view,
        });
    }

    /// Hands `error` and the frames it left to the debugger trap, once,
    /// before the program ends.
    #[cold]
    pub(crate) fn trap(&mut self, error: &Diagnostic) {
        let frames = std::mem::take(&mut self.trap_frames);
        if error.code != bn_diag::DiagId::DEBUG_TERMINATED.code()
            && let Some(trap) = self.debug_trap.as_deref_mut()
        {
            trap(error, &frames);
        }
    }
}
