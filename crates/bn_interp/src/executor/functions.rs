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
        let capture_session = self.call_depth == 0 && self.session_captured_symbols.is_some();
        let has_weak = !function.weak_symbols.is_empty();
        if !observed && !capture_session && !has_weak {
            let flow = self.run_unobserved(function, &mut symbols, &mut values)?;
            self.ownership_frames.pop();
            self.frame_pool.give_back(symbols, values);
            return Ok(flow);
        }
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
                        symbols.drain_into(captured);
                        self.frame_pool.give_back(symbols, values);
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

impl<'a> Executor<'a, '_> {
    /// Unobserved fast-path execution loop: no debugger hooks, event emitter,
    /// cancel flag, session capture, or weak locals. Keeps scalar SSA ops in a
    /// tight register-allocated loop and delegates all other instructions to a
    /// cold out-of-line helper.
    fn run_unobserved(
        &mut self,
        function: &'a Function,
        symbols: &mut SymbolSlots,
        values: &mut ValueSlots,
    ) -> Result<Flow, Diagnostic> {
        let blocks = &function.blocks;
        let dense_blocks = blocks.iter().enumerate().all(|(i, b)| b.id.0 as usize == i);
        let mut block = function.entry;
        let mut previous_block = None;
        let mut any_released = false;
        loop {
            let current = if dense_blocks && (block.0 as usize) < blocks.len() {
                &blocks[block.0 as usize]
            } else {
                find_block(function, block)?
            };
            for (index, instruction) in current.instructions.iter().enumerate() {
                match instruction {
                    Instruction::Constant { destination, .. } if values.has(*destination) => {
                        continue;
                    }
                    Instruction::Load {
                        destination,
                        symbol,
                        ..
                    } if !any_released => {
                        if let Some(loaded) = symbols.get(*symbol) {
                            match loaded {
                                Value::Integer(i, k) => {
                                    values.set_int(*destination, *i, *k);
                                    continue;
                                }
                                Value::Float(f, k) => {
                                    values.set_float(*destination, *f, *k);
                                    continue;
                                }
                                Value::Boolean(b) => {
                                    values.set_bool(*destination, *b);
                                    continue;
                                }
                                _ => {}
                            }
                        }
                    }
                    Instruction::Store {
                        symbol,
                        value: source,
                        previous: None,
                        ty: Type::Integer(tk),
                        ..
                    } if !any_released => {
                        if let Some(Value::Integer(i, ik)) = values.get(*source)
                            && ik == tk
                        {
                            symbols.set_int(*symbol, *i, *ik);
                            continue;
                        }
                    }
                    Instruction::Binary {
                        destination,
                        operator,
                        left,
                        right,
                        ty,
                        ..
                    } => {
                        if let (Some(Value::Integer(l, _)), Some(Value::Integer(r, _))) =
                            (values.get(*left), values.get(*right))
                        {
                            match operator {
                                BinaryOp::Plus
                                | BinaryOp::Minus
                                | BinaryOp::Star
                                | BinaryOp::Percent => {
                                    if let Type::Integer(
                                        kind @ (bn_types::IntegerType::Int32
                                        | bn_types::IntegerType::Int64),
                                    ) = *ty
                                    {
                                        #[allow(clippy::cast_possible_truncation)]
                                        let (l64, r64) = (*l as i64, *r as i64);
                                        if i128::from(l64) == *l && i128::from(r64) == *r {
                                            let result = match operator {
                                                BinaryOp::Plus => l64.checked_add(r64),
                                                BinaryOp::Minus => l64.checked_sub(r64),
                                                BinaryOp::Star => l64.checked_mul(r64),
                                                BinaryOp::Percent if r64 != 0 => {
                                                    if l64 >= 0 && r64 > 0 {
                                                        Some(l64 % r64)
                                                    } else {
                                                        l64.checked_rem_euclid(r64)
                                                    }
                                                }
                                                _ => None,
                                            };
                                            if let Some(result) = result
                                                && (kind == bn_types::IntegerType::Int64
                                                    || i32::try_from(result).is_ok())
                                            {
                                                values.set_int(
                                                    *destination,
                                                    i128::from(result),
                                                    kind,
                                                );
                                                continue;
                                            }
                                        }
                                    }
                                }
                                BinaryOp::Less
                                | BinaryOp::LessEqual
                                | BinaryOp::Greater
                                | BinaryOp::GreaterEqual
                                | BinaryOp::Assign
                                | BinaryOp::NotEqual => {
                                    if matches!(ty, Type::Boolean) {
                                        let b = match operator {
                                            BinaryOp::Less => *l < *r,
                                            BinaryOp::LessEqual => *l <= *r,
                                            BinaryOp::Greater => *l > *r,
                                            BinaryOp::GreaterEqual => *l >= *r,
                                            BinaryOp::Assign => *l == *r,
                                            BinaryOp::NotEqual => *l != *r,
                                            _ => unreachable!(),
                                        };
                                        values.set_bool(*destination, b);
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(code) = self.step_unobserved_cold(
                    function,
                    current,
                    index,
                    instruction,
                    previous_block,
                    symbols,
                    values,
                    &mut any_released,
                )? {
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
                    let taken = if let Some(Value::Boolean(b)) = values.get(*condition) {
                        *b
                    } else {
                        boolean(value(values, *condition, function.span)?, function.span)?
                    };
                    block = if taken { *then_block } else { *else_block };
                }
                Terminator::Return { value: result } => {
                    let returned = result
                        .map(|result| value(values, result, function.span).cloned())
                        .transpose()?;
                    return Ok(Flow::Return(returned));
                }
                Terminator::Stop { code } => {
                    let code = integer(value(values, *code, function.span)?, function.span)?.0;
                    return Ok(Flow::Stop(code));
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn step_unobserved_cold(
        &mut self,
        function: &'a Function,
        current: &bn_ir::BasicBlock,
        index: usize,
        instruction: &Instruction,
        previous_block: Option<bn_ir::BlockId>,
        symbols: &mut SymbolSlots,
        values: &mut ValueSlots,
        any_released: &mut bool,
    ) -> Result<Option<i128>, Diagnostic> {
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
            let selected = value(values, source, *span)?.clone();
            set(values, *destination, selected);
        } else {
            if matches!(instruction, Instruction::EndBinding { .. }) {
                *any_released = true;
            }
            if let Err(error) = self.instruction(instruction, symbols, values) {
                if self.debug_trap.is_some() {
                    self.keep_trap_frame(function, instruction.span(), symbols, values, &error);
                }
                return Err(error);
            }
        }
        if self.stop_code.is_some()
            && !is_stop_check(instruction)
            && !current
                .instructions
                .get(index + 1)
                .is_some_and(is_stop_check)
            && let Some(code) = self.stop_code.take()
        {
            return Ok(Some(code));
        }
        Ok(None)
    }
}
