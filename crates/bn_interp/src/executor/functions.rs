//! Running a function: the `FunctionExecution` entry point that calls, class initialisation and destruction re-enter.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::observation::is_stop_check;
use super::*;

impl<'a> FunctionExecution<'a> for Executor<'a, '_> {
    fn function(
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
                } else if let Err(error) = self.instruction(instruction, &mut symbols, &mut values)
                {
                    if self.debug_trap.is_some() {
                        self.keep_trap_frame(
                            function,
                            instruction.span(),
                            &symbols,
                            &values,
                            &error,
                        );
                    }
                    return Err(error);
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
}
