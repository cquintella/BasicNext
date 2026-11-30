#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl<'a> Executor<'a, '_> {
    pub fn function(
        &mut self,
        function: &'a Function,
        arguments: Vec<Value>,
    ) -> Result<Flow, Diagnostic> {
        if arguments.len() != function.parameters.len() {
            return Err(super::super::type_mismatch(
                format!("{} argument(s)", function.parameters.len()),
                format!("{} argument(s)", arguments.len()),
                format!("FUNCTION {}", function.name),
                function.span,
            ));
        }
        let args = if self.emitter.is_some() {
            function
                .parameters
                .iter()
                .zip(&arguments)
                .map(|(param, val)| {
                    let name = function
                        .symbol_names
                        .get(param)
                        .cloned()
                        .unwrap_or_else(|| format!("symbol#{}", param.value()));
                    (name, format!("{val:?}"))
                })
                .collect()
        } else {
            Vec::new()
        };
        let (mut symbols, mut values) = self.frame_pool.take();
        symbols.extend(function.parameters.iter().copied().zip(arguments));
        if self.call_depth == 0 {
            symbols.extend(self.session_bindings.drain());
        }
        // Parameters are borrowed: the lowering emits every ownership
        // operation, so a call only tracks which bindings ended.
        self.ownership_frames
            .push(OwnershipFrame::new(&function.weak_symbols));
        if let Some(emitter) = self.emitter.as_deref_mut() {
            emitter.emit(&Event::FunctionEntry {
                function: function.name.clone(),
                depth: self.call_depth,
                span: function.span,
                args,
            });
        }
        // A plain run (no debugger, tracer or cancel flag) tests none of them
        // per instruction.
        let observed = self.is_observed();
        let mut block = function.entry;
        let mut previous_block = None;
        loop {
            let current = find_block(function, block)?;
            for (index, instruction) in current.instructions.iter().enumerate() {
                if observed {
                    self.observe(function, instruction, &symbols, &values)?;
                }
                if let Instruction::Phi {
                    destination,
                    incoming,
                    span,
                    ..
                } = instruction
                {
                    let predecessor = previous_block.ok_or_else(|| {
                        runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            "Phi cannot execute in the function entry block",
                            *span,
                        )
                    })?;
                    let source = incoming
                        .iter()
                        .find(|(candidate, _)| *candidate == predecessor)
                        .map(|(_, source)| *source)
                        .ok_or_else(|| {
                            runtime_error(
                                bn_diag::DiagId::INVALID_IR,
                                "Phi has no incoming value for the predecessor block",
                                *span,
                            )
                        })?;
                    let selected = value(&values, source, *span)?.clone();
                    set(&mut values, *destination, selected);
                } else {
                    self.instruction(instruction, &mut symbols, &mut values)?;
                }
                // A STOP in a call the IR checks (`$stopping` follows) is
                // handled by the IR, which releases this function's locals
                // first (0.7.md, "`STOP`"); any other one stops at once.
                if self.stop_code.is_some()
                    && !is_stop_check(instruction)
                    && !current
                        .instructions
                        .get(index + 1)
                        .is_some_and(is_stop_check)
                    && let Some(code) = self.stop_code.take()
                {
                    self.ownership_frames.pop();
                    return Ok(Flow::Stop(code));
                }
            }
            match &current.terminator {
                Terminator::Jump { target } => {
                    previous_block = Some(block);
                    block = *target;
                }
                Terminator::Branch {
                    condition,
                    then_block,
                    else_block,
                } => {
                    previous_block = Some(block);
                    block = if boolean(value(&values, *condition, function.span)?, function.span)? {
                        *then_block
                    } else {
                        *else_block
                    };
                }
                Terminator::Return { value: result } => {
                    let returned = result
                        .map(|result| value(&values, result, function.span).cloned())
                        .transpose()?;
                    self.ownership_frames.pop();
                    if let Some(emitter) = self.emitter.as_deref_mut() {
                        emitter.emit(&Event::FunctionReturn {
                            function: function.name.clone(),
                            depth: self.call_depth,
                            span: function.span,
                            return_value: returned.as_ref().map(|v| format!("{v:?}")),
                        });
                    }
                    if self.call_depth == 0
                        && let Some(captured) = &mut self.session_captured_symbols
                    {
                        #[expect(
                            clippy::iter_over_hash_type,
                            reason = "inserts into a map: the order changes nothing"
                        )]
                        for (sym, val) in symbols {
                            captured.insert(sym, val);
                        }
                    } else {
                        self.frame_pool.give_back(symbols, values);
                    }
                    return Ok(Flow::Return(returned));
                }
                Terminator::Stop { code } => {
                    let code = integer(value(&values, *code, function.span)?, function.span)?.0;
                    self.ownership_frames.pop();
                    if let Some(emitter) = self.emitter.as_deref_mut() {
                        emitter.emit(&Event::FunctionReturn {
                            function: function.name.clone(),
                            depth: self.call_depth,
                            span: function.span,
                            return_value: Some(format!("Stop({code})")),
                        });
                    }
                    self.frame_pool.give_back(symbols, values);
                    return Ok(Flow::Stop(code));
                }
            }
        }
    }

    pub(crate) fn ensure_class(&mut self, class: &str, span: Span) -> Result<(), Diagnostic> {
        match self.class_init.get(class).copied() {
            Some(ClassInit::Ready) => return Ok(()),
            Some(ClassInit::Running) => {
                return Err(runtime_error(
                    bn_diag::DiagId::STATIC_INITIALIZATION_CYCLE,
                    format!("STATIC initialization of {class} reentered"),
                    span,
                ));
            }
            None => {}
        }
        self.class_init
            .insert(class.to_string(), ClassInit::Running);
        if let Some(index) = self.module.functions.iter().position(|function| {
            function.kind == bn_ir::FunctionKind::Init && function.owner.as_deref() == Some(class)
        }) {
            let function = &self.module.functions[index];
            match self.function(function, Vec::new())? {
                Flow::Stop(code) => self.stop_code = Some(code),
                Flow::Return(_) => {}
            }
        }
        self.class_init.insert(class.to_string(), ClassInit::Ready);
        Ok(())
    }
}

/// The function constant of a `$stopping` check, which the lowering emits
/// right after a call that may stop.
fn is_stop_check(instruction: &Instruction) -> bool {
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
    fn observe(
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
}
