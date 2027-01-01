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

/// Whether `instruction` ends a binding or a temporary, or checks a `STOP` in
/// the `DESTRUCTOR` that ran: no statement of the program, though its span is
/// that of the declaration. `RELEASE` begins with an `EndBinding`.
fn is_cleanup(instruction: &Instruction, values: &ValueSlots) -> bool {
    match instruction {
        Instruction::Take { .. } | Instruction::Release { .. } => true,
        Instruction::Call { callee, span, .. } => {
            matches!(value(values, *callee, *span), Ok(Value::Function(name))
                if name.as_ref() == bn_ir::names::STOPPING)
        }
        _ => is_stop_check(instruction),
    }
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
        Instruction::RunAs { .. } => "RunAs",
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
        Instruction::CheckDimensions { .. } => "CheckDimensions",
        Instruction::HoldMember { .. } => "HoldMember",
        Instruction::EnsureClass { .. } => "EnsureClass",
        Instruction::LoadStatic { .. } => "LoadStatic",
        Instruction::StoreStatic { .. } => "StoreStatic",
    }
}

/// The frame that is about to execute the instruction at `span`.
struct PausedFrame<'a, 'module, 'debug> {
    executor: &'a Executor<'module, 'debug>,
    function: &'a Function,
    /// `None` at a jump, which has no instruction.
    instruction: Option<&'a Instruction>,
    symbols: &'a SymbolSlots,
    values: &'a ValueSlots,
    span: Span,
}

impl crate::DebugPause for PausedFrame<'_, '_, '_> {
    fn view(&self) -> crate::KeptView {
        self.executor
            .debug_view(self.function, self.symbols, self.span)
    }

    fn bindings(&self) -> crate::KeptBindings {
        self.executor
            .debug_bindings(self.function, self.symbols, self.span)
    }

    fn may_wait(&self) -> bool {
        match self.instruction {
            Some(
                Instruction::DispatchAwait { .. }
                | Instruction::DispatchSubmit { .. }
                | Instruction::Input { .. },
            ) => true,
            Some(Instruction::Call {
                callee, arguments, ..
            }) => {
                let receiver = arguments.first();
                let receiver = receiver.and_then(|id| value(self.values, *id, self.span).ok());
                matches!(value(self.values, *callee, self.span), Ok(Value::Function(name))
                    if self.executor.calls_outside(name, receiver))
            }
            _ => false,
        }
    }

    fn evaluate(
        &self,
        watch: &bn_ir::watch::Watch,
        operation: bn_ir::watch::OperationType,
    ) -> Result<crate::DebugAnswer, Diagnostic> {
        self.executor.watch(
            watch,
            &super::watch::WatchScope {
                function: self.function,
                symbols: self.symbols,
                operation,
                span: self.span,
            },
        )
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

    /// Whether a call of `name` on `receiver` leaves the program: one of a
    /// library or of `HOST`, or a method of what one of them gave.
    fn calls_outside(&self, name: &str, receiver: Option<&Value>) -> bool {
        use bn_ir::callee::Callee;
        match self.callees().callee(name) {
            Some(Callee::Library { .. } | Callee::Host { .. }) => true,
            Some(Callee::Virtual { .. }) => !matches!(receiver, Some(Value::Object { .. })),
            Some(Callee::Function { .. } | Callee::Super(_) | Callee::Builtin) | None => false,
        }
    }

    /// Reports `instruction` to whoever watches the run, before it executes:
    /// the debugger hook, the tracer, the cancel flag and the debug
    /// controller, in that order.
    #[cold]
    pub(super) fn observe(
        &mut self,
        function: &Function,
        instruction: &Instruction,
        symbols: &SymbolSlots,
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
        if is_cleanup(instruction, values) {
            return Ok(());
        }
        self.ask_control(
            function,
            Some(instruction),
            instruction.span(),
            symbols,
            values,
        )
    }

    /// Reports a jump, a statement without an instruction, to the controller.
    #[cold]
    pub(super) fn observe_jump(
        &mut self,
        function: &Function,
        span: Span,
        symbols: &SymbolSlots,
        values: &ValueSlots,
    ) -> Result<(), Diagnostic> {
        self.ask_control(function, None, span, symbols, values)
    }

    /// Asks the debug controller, when there is one, whether the run goes on.
    fn ask_control(
        &mut self,
        function: &Function,
        instruction: Option<&Instruction>,
        span: Span,
        symbols: &SymbolSlots,
        values: &ValueSlots,
    ) -> Result<(), Diagnostic> {
        // The controller leaves its place while it reads the executor.
        let Some(control) = self.debug_control.take() else {
            return Ok(());
        };
        let pause = PausedFrame {
            executor: self,
            function,
            instruction,
            symbols,
            values,
            span,
        };
        let decision = control(&function.name, self.call_depth, span, &pause);
        self.debug_control = Some(control);
        if decision == DebugDecision::Terminate {
            return Err(runtime_error(
                bn_diag::DiagId::DEBUG_TERMINATED,
                "execution terminated by debugger",
                span,
            ));
        }
        Ok(())
    }

    /// Keeps `function`'s frame as `error` leaves it, when a debugger trap
    /// watches the run: its bindings are those the frame holds at the
    /// failure, since nothing runs between the failure and here; the innermost one
    /// has the live objects too. At most
    /// [`DEBUG_TRAP_FRAMES`] frames are kept, the innermost first; an end the
    /// debugger asked for is not kept.
    #[cold]
    pub(super) fn keep_trap_frame(
        &mut self,
        function: &Function,
        span: bn_source::Span,
        symbols: &SymbolSlots,
        error: &Diagnostic,
    ) {
        if self.debug_trap.is_none()
            || self.trap_frames.len() >= crate::DEBUG_TRAP_FRAMES
            || error.code == bn_diag::DiagId::DEBUG_TERMINATED.code()
        {
            return;
        }
        // The live objects are those of the program, not of a frame.
        let view = if self.trap_frames.is_empty() {
            self.debug_view(function, symbols, span)
        } else {
            crate::KeptView {
                variables: self.debug_bindings(function, symbols, span),
                arc: Vec::new(),
            }
        };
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
