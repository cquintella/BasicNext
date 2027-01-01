// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0.

#[allow(clippy::wildcard_imports)]
use super::*;

impl Builder<'_> {
    pub(crate) fn statements(&mut self, statements: &[Statement]) -> Result<(), Diagnostic> {
        for statement in statements {
            if self.terminated() {
                break;
            }
            self.statement(statement)?;
            if !self.terminated() {
                self.release_temporaries(None);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)] // IR cases mirror the statement AST.
    pub(super) fn statement(&mut self, statement: &Statement) -> Result<(), Diagnostic> {
        match statement {
            Statement::Binding {
                initializer,
                additional_names,
                additional_name_spans,
                additional_initializers,
                type_ref,
                supplied,
                span,
                ..
            } => {
                let ty = type_at(self.model, *span)?;
                if *supplied && initializer.is_none() {
                    // The session holds the value: the turn stores nothing. The
                    // binding still owns it for `RELEASE`; the session entry's
                    // outer scope is never released at the end of the turn.
                    let symbol = self.symbol(*span)?;
                    let computed = self.computed_dimensions(type_ref)?;
                    let declared = declared_vectors(&ty, &computed);
                    if !declared.is_empty() && !is_computed_vector(&ty) {
                        self.declared_dimensions.insert(symbol, declared);
                    }
                    if type_ref
                        .alternatives
                        .first()
                        .is_some_and(|atom| atom.name == "WEAK")
                    {
                        self.weak_locals.insert(symbol);
                    } else if self.is_arc(&ty) {
                        self.declare_owner(symbol, ty, *span);
                    }
                    return Ok(());
                }
                let mut bindings = vec![(self.symbol(*span)?, initializer.as_ref(), *span)];
                bindings.extend(additional_names.iter().enumerate().map(|(index, _)| {
                    let binding_span = additional_name_spans[index];
                    (
                        self.symbol(binding_span).expect("validated binding symbol"),
                        additional_initializers.get(index),
                        binding_span,
                    )
                }));
                let weak = type_ref
                    .alternatives
                    .first()
                    .is_some_and(|atom| atom.name == "WEAK");
                let computed = self.computed_dimensions(type_ref)?;
                // The value of a turn's expression has the lengths it has.
                let declared = if *supplied {
                    Vec::new()
                } else {
                    declared_vectors(&ty, &computed)
                };
                for (symbol, initializer, binding_span) in bindings {
                    let initialized = initializer.is_some();
                    let mut value = if let Some(initializer) = initializer {
                        let value = self.expression(initializer)?;
                        self.patch_await_type(value, ty.clone());
                        value
                    } else {
                        self.default_value(ty.clone(), type_ref, &computed, binding_span)?
                    };
                    if !initialized && is_computed_vector(&ty) && self.session_owned_scope {
                        for vector in &declared {
                            self.check_dimensions(value, &ty, vector, Some(symbol), binding_span);
                        }
                    }
                    if weak {
                        // A weak binding owns nothing.
                        self.weak_locals.insert(symbol);
                    } else if !declared.is_empty() && (initialized || !is_computed_vector(&ty)) {
                        value =
                            self.checked_copy(value, &ty, &declared, Some(symbol), binding_span);
                        // An assignment to a vector finds its dimensions in the
                        // vector it replaces; an alternative may hold none.
                        if !is_computed_vector(&ty) {
                            self.declared_dimensions.insert(symbol, declared.clone());
                        }
                        if self.is_arc(&ty) {
                            self.declare_owner(symbol, ty.clone(), binding_span);
                        }
                    } else if self.is_arc(&ty) {
                        value = self.owned_value(value, binding_span);
                        self.declare_owner(symbol, ty.clone(), binding_span);
                    }
                    self.emit(Instruction::Store {
                        previous: None,
                        symbol,
                        value,
                        ty: ty.clone(),
                        span: binding_span,
                    });
                }
            }
            Statement::Destructuring {
                bindings,
                source,
                span,
            } => self.destructure(bindings, source, *span)?,
            Statement::Assignment {
                target,
                operator,
                value,
                span,
            } => {
                if compound_binary_operator(operator).is_some() {
                    self.compound_assignment(target, value, *span)?;
                } else {
                    // The place first, then the value (0.7.md, "Evaluation
                    // order"); the write uses that one place.
                    let target_type = expression_type(self.model, target)?;
                    let mut place = self.resolve_place(target, self.may_run_code(value))?;
                    self.keep_place(&mut place, value);
                    self.check_destructor_assignment(&place, value)?;
                    let mut result = self.expression(value)?;
                    if self.holds_borrowed_row(value) {
                        // The rows may be those of the target (`g = [g[1], g[0]]`).
                        result = self.copied_vector(result, value.span);
                    }
                    self.patch_await_type(result, target_type.clone());
                    self.assign_place(place, result, &target_type, *span)?;
                    if self.model.completing_targets.contains(&target.id) {
                        self.complete_fields(*span)?;
                    }
                }
            }
            Statement::Print {
                values,
                stream,
                span,
            } => {
                let values = self.operands(values, false)?;
                self.emit(Instruction::Print {
                    values,
                    stream: *stream,
                    span: *span,
                });
            }
            Statement::Input {
                prompt,
                target,
                span,
            } => {
                let prompt = prompt
                    .as_ref()
                    .map(|prompt| self.expression(prompt))
                    .transpose()?;
                let ty = expression_type(self.model, target)?;
                let destination = self.value();
                self.emit(Instruction::Input {
                    destination,
                    prompt,
                    ty,
                    span: *span,
                });
                self.store_to_target(target, destination, *span)?;
            }
            Statement::ClearScreen { console, span } => {
                let console = self.expression(console)?;
                self.emit(Instruction::ClearScreen {
                    console,
                    span: *span,
                });
            }
            Statement::Beep { console, span } => {
                let console = self.expression(console)?;
                self.emit(Instruction::Beep {
                    console,
                    span: *span,
                });
            }
            Statement::Call { expression, .. } => {
                self.expression(expression)?;
            }
            Statement::Return { value, span } => {
                if value.is_none() {
                    self.mark_jump(*span);
                }
                let mut value = value
                    .as_ref()
                    .map(|value| self.returned(value))
                    .transpose()?;
                // The caller receives an owned reference; then every open
                // scope releases its locals.
                value = value.map(|value| self.owned_value(value, *span));
                // It stays this function's until the return: a `DESTRUCTOR` of
                // a local may stop first.
                if let Some(value) = value
                    && self
                        .value_types
                        .get(&value)
                        .is_some_and(|ty| self.is_arc(ty))
                {
                    self.owned.push((value, *span));
                }
                self.release_scopes(0);
                if let Some(epilogue) = self.destructor_exit {
                    self.terminate(Terminator::Jump { target: epilogue });
                } else {
                    self.terminate(Terminator::Return { value });
                }
            }
            Statement::Stop { code, .. } => {
                let code = self.expression(code)?;
                // 0.7.md, "`STOP`": this function's locals are released;
                // each caller releases its own after the call (`stop_check`).
                self.release_scopes(0);
                self.terminate(Terminator::Stop { code });
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => self.if_statement(branches, otherwise.as_ref())?,
            Statement::While {
                condition, body, ..
            } => self.while_statement(condition, body)?,
            Statement::Repeat {
                body, condition, ..
            } => self.repeat_statement(body, condition)?,
            Statement::For { header, body, span } => self.for_statement(header, body, *span)?,
            Statement::Control { kind, target, span } => {
                self.mark_jump(*span);
                let targets = self
                    .loops
                    .iter()
                    .rev()
                    .find(|targets| targets.kind == target)
                    .ok_or_else(|| ir_error("loop target is missing", *span))?;
                let scope_depth = targets.scope_depth;
                let held_depth = targets.held_depth;
                let destination = if kind == "EXIT" {
                    targets.exit
                } else {
                    targets.continue_at
                };
                self.release_scopes(scope_depth);
                self.release_held_from(held_depth);
                self.terminate(Terminator::Jump {
                    target: destination,
                });
            }
            Statement::Release { value, span } => self.release_statement(value, *span)?,
            Statement::MemberFunction { .. } => {}
        }
        Ok(())
    }

    /// Stores `value` into the assignment target `target` (binding, element,
    /// member, field, static, or a place below a `STRUCT` value). Shared by
    /// assignment statements and increment-expressions (0.6.1 S1').
    /// `target op= b`, which the parser wrote as `target = (target) op b`
    /// (`ast::Statement::assignment`). The place is evaluated once and first,
    /// then read, then `b` (0.7.md, "Evaluation order", "Compound
    /// assignment"); the read and the write use that one place.
    fn compound_assignment(
        &mut self,
        target: &Expression,
        value: &Expression,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let ExpressionKind::Binary {
            operator,
            left: read,
            right,
        } = &value.kind
        else {
            panic!("the parser writes a compound assignment with a binary value");
        };
        let mut place = self.resolve_place(target, self.may_run_code(right))?;
        self.keep_place(&mut place, right);
        let mut current = self.read_place_as(&place, read)?;
        if self.may_run_code(right) {
            current = self.keep(current, read.span);
        }
        let operand = self.expression(right)?;
        let result = self.value();
        let binary_op = bn_ir::BinaryOp::from_name(operator).ok_or_else(|| {
            ir_error(
                unknown_operator("msg.unknown_binary_operator", operator),
                span,
            )
        })?;
        self.emit(Instruction::Binary {
            destination: result,
            operator: binary_op,
            left: current,
            right: operand,
            ty: expression_type(self.model, value)?,
            span,
        });
        let target_type = expression_type(self.model, target)?;
        self.assign_place(place, result, &target_type, span)
    }

    pub(crate) fn store_to_target(
        &mut self,
        target: &Expression,
        value: ValueId,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let place = self.resolve_place(target, false)?;
        let target_type = expression_type(self.model, target)?;
        self.assign_place(place, value, &target_type, span)
    }

    /// `RELEASE x` (0.7.md, "`RELEASE`"): the
    /// binding ends (`EndBinding`); a local that owns a reference gives it up
    /// (`Take` + `Release`); a parameter or a weak local owns none; a local
    /// of another type hands its content to `Release`, which closes a native
    /// handle and does nothing to a primary.
    fn release_statement(&mut self, value: &Expression, span: Span) -> Result<(), Diagnostic> {
        let AssignPlace::Binding { symbol, indices } = self.assignment_place(value, false)? else {
            return Err(ir_error("RELEASE target is not a binding", span));
        };
        if !indices.is_empty() {
            return Err(ir_error("RELEASE target is not a binding", span));
        }
        let ty = expression_type(self.model, value)?;
        // The diagnostics of a released binding point at its name.
        self.emit(Instruction::EndBinding {
            symbol,
            span: value.span,
        });
        let owner = self
            .scopes
            .iter()
            .flatten()
            .any(|(local, _, _)| *local == symbol);
        let borrowed = self.parameters.contains(&symbol)
            || self.weak_locals.contains(&symbol)
            || self.is_arc(&ty);
        if !owner && borrowed {
            return Ok(());
        }
        let destructor = destructor_name(self.model, value, self.methods, &self.prefix);
        let taken = self.value();
        self.emit(Instruction::Take {
            destination: taken,
            symbol,
            ty,
            span,
        });
        self.emit(Instruction::Release {
            value: taken,
            destructor: if owner { None } else { destructor },
            span,
        });
        Ok(())
    }

    /// Lowers a block body in its own scope: its ARC locals are released
    /// when the block falls through.
    pub(crate) fn scoped_statements(&mut self, statements: &[Statement]) -> Result<(), Diagnostic> {
        self.scopes.push(Vec::new());
        let lowered = self.statements(statements);
        if lowered.is_ok() && !self.terminated() {
            self.release_scopes(self.scopes.len() - 1);
        }
        self.scopes.pop();
        lowered
    }
}

/// One `FOR EACH`: the scalar binding, its body, and the block `EXIT FOR` uses.
struct Each<'a> {
    element_type: &'a Type,
    symbol: SymbolId,
    body: &'a [Statement],
    leave: BlockId,
    span: Span,
}

/// The index of one rank of a `FOR EACH` (a row, or the scalar elements).
struct IndexCursor {
    preheader: BlockId,
    condition_block: BlockId,
    next_block: BlockId,
    index: ValueId,
    loop_index: ValueId,
    next_index: ValueId,
}

impl Builder<'_> {
    pub(super) fn if_statement(
        &mut self,
        branches: &[crate::ast::IfBranch],
        otherwise: Option<&AstBlock>,
    ) -> Result<(), Diagnostic> {
        let join = self.block();
        let depth = self.scopes.len();
        // The names the conditions leave to the branches that follow.
        self.scopes.push(Vec::new());
        for branch in branches {
            let body = self.block();
            let next = self.block();
            let condition = self.expression(&branch.condition)?;
            let tested = self.take_tested();
            self.terminate(Terminator::Branch {
                condition,
                then_block: body,
                else_block: next,
            });
            self.current = body;
            self.scopes.push(Vec::new());
            self.keep_usable(&branch.condition, true, &tested);
            self.scoped_statements(&branch.body.statements)?;
            if !self.terminated() {
                self.release_scopes(depth);
            }
            self.scopes.pop();
            self.jump_if_open(join);
            self.current = next;
            self.keep_usable(&branch.condition, false, &tested);
        }
        if let Some(otherwise) = otherwise {
            self.scoped_statements(&otherwise.statements)?;
        }
        if crate::tested_names::only_untaken_path_continues(branches, otherwise.is_some()) {
            // The rest of the enclosing block can use them.
            let kept = self.scopes.pop().unwrap_or_default();
            if let Some(enclosing) = self.scopes.last_mut() {
                enclosing.extend(kept);
            }
        } else {
            if !self.terminated() {
                self.release_scopes(depth);
            }
            self.scopes.pop();
        }
        self.jump_if_open(join);
        self.current = join;
        Ok(())
    }

    pub(super) fn while_statement(
        &mut self,
        condition: &Expression,
        body: &AstBlock,
    ) -> Result<(), Diagnostic> {
        let condition_block = self.block();
        let body_block = self.block();
        let exit = self.block();
        self.terminate(Terminator::Jump {
            target: condition_block,
        });
        self.current = condition_block;
        let value = self.expression(condition)?;
        let tested = self.take_tested();
        self.terminate(Terminator::Branch {
            condition: value,
            then_block: body_block,
            else_block: exit,
        });
        self.current = body_block;
        let depth = self.scopes.len();
        self.loops.push(LoopTargets {
            kind: "WHILE",
            exit,
            continue_at: condition_block,
            scope_depth: depth,
            held_depth: self.held.len(),
        });
        self.scopes.push(Vec::new());
        self.keep_usable(condition, true, &tested);
        self.scoped_statements(&body.statements)?;
        if !self.terminated() {
            self.release_scopes(depth);
        }
        self.scopes.pop();
        self.loops.pop();
        self.jump_if_open(condition_block);
        self.current = exit;
        // After the loop nothing uses the names of its condition.
        self.release_tested(tested);
        Ok(())
    }

    pub(super) fn repeat_statement(
        &mut self,
        body: &AstBlock,
        condition: &Expression,
    ) -> Result<(), Diagnostic> {
        let body_block = self.block();
        let condition_block = self.block();
        let exit = self.block();
        self.terminate(Terminator::Jump { target: body_block });
        self.current = body_block;
        self.loops.push(LoopTargets {
            kind: "REPEAT",
            exit,
            continue_at: condition_block,
            scope_depth: self.scopes.len(),
            held_depth: self.held.len(),
        });
        self.scoped_statements(&body.statements)?;
        self.loops.pop();
        self.jump_if_open(condition_block);
        self.current = condition_block;
        let value = self.expression(condition)?;
        self.terminate(Terminator::Branch {
            condition: value,
            then_block: exit,
            else_block: body_block,
        });
        self.current = exit;
        Ok(())
    }

    #[allow(clippy::too_many_lines)] // Counted and FOR EACH lowering share loop target handling.
    pub(super) fn for_statement(
        &mut self,
        header: &ForHeader,
        body: &AstBlock,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let binding_span = header.binding_span();
        match header {
            ForHeader::Counted {
                start, end, step, ..
            } => {
                let symbol = self.symbol(binding_span)?;
                let variable_type = type_at(self.model, binding_span)?;
                let start = self.expression(start)?;
                let end = self.expression(end)?;
                let step = if let Some(step) = step {
                    self.expression(step)?
                } else {
                    self.integer_one(variable_type.clone(), span)
                };
                self.emit(Instruction::Store {
                    previous: None,
                    symbol,
                    value: start,
                    ty: variable_type.clone(),
                    span,
                });
                let condition_block = self.block();
                let body_block = self.block();
                let next_block = self.block();
                let exit = self.block();
                self.terminate(Terminator::Jump {
                    target: condition_block,
                });
                self.current = condition_block;
                let current = self.load(symbol, variable_type.clone(), span);
                let condition = self.value();
                let for_condition = self.function_constant(bn_ir::names::FOR_CONDITION, span);
                self.emit(Instruction::Call {
                    destination: condition,
                    callee: for_condition,
                    arguments: vec![current, end, step],
                    ty: Type::Boolean,
                    span,
                });
                self.terminate(Terminator::Branch {
                    condition,
                    then_block: body_block,
                    else_block: exit,
                });
                self.current = body_block;
                self.loops.push(LoopTargets {
                    kind: "FOR",
                    exit,
                    continue_at: next_block,
                    scope_depth: self.scopes.len(),
                    held_depth: self.held.len(),
                });
                self.scoped_statements(&body.statements)?;
                self.loops.pop();
                self.jump_if_open(next_block);
                self.current = next_block;
                let current = self.load(symbol, variable_type.clone(), span);
                let fits = self.value();
                let for_fits = self.function_constant(bn_ir::names::FOR_FITS, span);
                self.emit(Instruction::Call {
                    destination: fits,
                    callee: for_fits,
                    arguments: vec![current, step],
                    ty: Type::Boolean,
                    span,
                });
                let step_block = self.block();
                self.terminate(Terminator::Branch {
                    condition: fits,
                    then_block: step_block,
                    else_block: exit,
                });
                self.current = step_block;
                let current = self.load(symbol, variable_type.clone(), span);
                let next = self.value();
                self.emit(Instruction::Binary {
                    destination: next,
                    operator: bn_ir::BinaryOp::Plus,
                    left: current,
                    right: step,
                    ty: variable_type.clone(),
                    span,
                });
                self.emit(Instruction::Store {
                    previous: None,
                    symbol,
                    value: next,
                    ty: variable_type,
                    span,
                });
                self.terminate(Terminator::Jump {
                    target: condition_block,
                });
                self.current = exit;
            }
            ForHeader::Each { iterable, .. } => {
                let symbol = self.symbol(binding_span)?;
                let vector = self.iterated(iterable, body)?;
                let vector_ty = expression_type(self.model, iterable)?;
                let element_type = type_at(self.model, binding_span)?;
                let exit = self.block();
                let each = Each {
                    element_type: &element_type,
                    symbol,
                    body: &body.statements,
                    leave: exit,
                    span,
                };
                self.for_each_over(vector, &vector_ty, exit, &each)?;
            }
        }
        Ok(())
    }

    /// `FOR EACH` over `vector`. A vector of more than one dimension is stored
    /// as rows; each row is visited, then its elements, in row-major order.
    /// `finished` follows this rank (the next outer row, or `each.leave`).
    fn for_each_over(
        &mut self,
        vector: ValueId,
        vector_ty: &Type,
        finished: BlockId,
        each: &Each<'_>,
    ) -> Result<(), Diagnostic> {
        // `terminate` releases owned temporaries. A vector literal is owned,
        // and the loop uses it after that release. Hold it until the loop ends.
        self.hold_across_loop(vector, finished, each.leave, each.span);
        let row = match vector_ty {
            Type::Vector {
                element,
                dimensions,
            } if dimensions.len() > 1 => Some(Type::Vector {
                element: element.clone(),
                dimensions: dimensions[1..].to_vec(),
            }),
            _ => None,
        };
        let index_ty = Type::Integer(crate::types::IntegerType::Int32);
        let index = self.value();
        self.emit(Instruction::Constant {
            destination: index,
            value: Constant::Integer("0".into()),
            ty: index_ty.clone(),
            span: each.span,
        });
        let length = self.value();
        self.emit(Instruction::Length {
            destination: length,
            vector,
            unit: bn_ir::LengthUnit::Rows,
            span: each.span,
        });
        // Before `preheader` is read: a release may end the current block.
        self.release_temporaries(None);
        let condition_block = self.block();
        let body_block = self.block();
        let next_block = self.block();
        let cursor = IndexCursor {
            preheader: self.current,
            condition_block,
            next_block,
            index,
            loop_index: self.value(),
            next_index: self.value(),
        };
        self.terminate(Terminator::Jump {
            target: condition_block,
        });
        self.current = condition_block;
        let condition = self.value();
        self.emit(Instruction::Binary {
            destination: condition,
            operator: bn_ir::BinaryOp::Less,
            left: cursor.loop_index,
            right: length,
            ty: Type::Boolean,
            span: each.span,
        });
        self.terminate(Terminator::Branch {
            condition,
            then_block: body_block,
            else_block: finished,
        });
        self.current = body_block;
        let element = self.value();
        let indexed = row.clone().unwrap_or_else(|| each.element_type.clone());
        self.emit(Instruction::Index {
            destination: element,
            object: vector,
            index: cursor.loop_index,
            ty: indexed,
            span: each.span,
        });
        // A row walks its own loop and branches here when that row ends, so
        // this rank always has a back edge. A scalar body may leave instead.
        let continues = if let Some(row_ty) = row {
            self.for_each_over(element, &row_ty, next_block, each)?;
            true
        } else {
            self.bind_each_element(element, each, next_block)?
        };
        self.finish_index_loop(&cursor, &index_ty, continues, each.span);
        self.current = finished;
        let held = self.held.len();
        self.held.retain(|(held, _)| *held != vector);
        if self.held.len() < held {
            self.check_arrival(vector, each.span);
        }
        Ok(())
    }

    /// An owned temporary must survive the jump that opens the loop.
    /// `EXIT FOR` and normal completion are different blocks when this rank
    /// is a row; each path releases the value once. `RETURN` releases it
    /// through `held` because that path never reaches those blocks.
    fn hold_across_loop(&mut self, value: ValueId, finished: BlockId, leave: BlockId, span: Span) {
        let Some(index) = self.owned.iter().position(|(owned, _)| *owned == value) else {
            return;
        };
        self.owned.remove(index);
        self.held.push((value, span));
        self.release_on_arrival(finished, value, span);
        if leave != finished {
            self.release_on_arrival(leave, value, span);
        }
    }

    fn release_on_arrival(&mut self, block: BlockId, value: ValueId, span: Span) {
        self.blocks[block.0 as usize].instructions.insert(
            0,
            Instruction::Release {
                value,
                destructor: None,
                span,
            },
        );
        if let Some(jump) = self.jumps.get_mut(&block) {
            jump.before += 1;
        }
    }

    /// Binds one scalar element, runs the body, and reports whether any path
    /// reaches `next_block`, by its end or a `CONTINUE FOR`. The element is its own scope when it is counted.
    fn bind_each_element(
        &mut self,
        mut element: ValueId,
        each: &Each<'_>,
        next_block: BlockId,
    ) -> Result<bool, Diagnostic> {
        let scope_depth = self.scopes.len();
        let body_start = self.current.0 as usize;
        let owns_element = self.is_arc(each.element_type);
        if owns_element {
            element = self.owned_value(element, each.span);
            self.scopes.push(Vec::new());
            self.declare_owner(each.symbol, each.element_type.clone(), each.span);
        }
        self.emit(Instruction::Store {
            previous: None,
            symbol: each.symbol,
            value: element,
            ty: each.element_type.clone(),
            span: each.span,
        });
        self.loops.push(LoopTargets {
            kind: "FOR",
            exit: each.leave,
            continue_at: next_block,
            scope_depth,
            held_depth: self.held.len(),
        });
        self.scoped_statements(each.body)?;
        self.loops.pop();
        if owns_element {
            if !self.terminated() {
                self.release_scopes(self.scopes.len() - 1);
            }
            self.scopes.pop();
        }
        self.jump_if_open(next_block);
        Ok(self.blocks[body_start..]
            .iter()
            .any(|block| match block.terminator {
                Some(Terminator::Jump { target }) => target == next_block,
                Some(Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                }) => then_block == next_block || else_block == next_block,
                _ => false,
            }))
    }

    /// Increments the index and joins it with the value from the preheader.
    fn finish_index_loop(
        &mut self,
        cursor: &IndexCursor,
        index_ty: &Type,
        continues: bool,
        span: Span,
    ) {
        self.current = cursor.next_block;
        let one = self.integer_one(index_ty.clone(), span);
        self.emit(Instruction::Binary {
            destination: cursor.next_index,
            operator: bn_ir::BinaryOp::Plus,
            left: cursor.loop_index,
            right: one,
            ty: index_ty.clone(),
            span,
        });
        self.terminate(Terminator::Jump {
            target: cursor.condition_block,
        });
        let mut incoming = vec![(cursor.preheader, cursor.index)];
        if continues {
            incoming.push((cursor.next_block, cursor.next_index));
        }
        self.blocks[cursor.condition_block.0 as usize]
            .instructions
            .insert(
                0,
                Instruction::Phi {
                    destination: cursor.loop_index,
                    incoming,
                    ty: index_ty.clone(),
                    span,
                },
            );
    }
}
