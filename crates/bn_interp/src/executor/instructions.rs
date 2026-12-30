//! Executing one IR instruction.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    pub fn instruction(
        &mut self,
        instruction: &Instruction,
        symbols: &mut SymbolSlots,
        values: &mut ValueSlots,
    ) -> Result<(), Diagnostic> {
        match instruction {
            Instruction::Retain {
                destination,
                value: source,
                span,
                ..
            } => {
                let retained = value(values, *source, *span)?.clone();
                self.retain_owned_value(&retained, *span)?;
                set(values, *destination, retained);
            }
            Instruction::Take {
                destination,
                symbol,
                ..
            } => {
                // An emptied binding (taken by `RELEASE` earlier on this
                // path) yields NULL, which holds no reference.
                let taken = symbols.remove(*symbol).unwrap_or(Value::Null);
                set(values, *destination, taken);
            }
            Instruction::TakeMember {
                destination,
                object,
                member,
                span,
                ..
            } => {
                let bn_ir::MemberRef { field, name, .. } = &**member;
                let Value::Object { handle, .. } = value(values, *object, *span)? else {
                    return Err(runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "TakeMember needs an object",
                        *span,
                    ));
                };
                let handle = *handle;
                let slot = super::fields::field_slot(field.as_ref(), *span)?;
                let taken = self
                    .objects
                    .get_mut(handle, 0, *span)?
                    .fields
                    .get_mut(slot)
                    .map(|field| std::mem::replace(field, Value::Null))
                    .ok_or_else(|| super::super::name_not_found(name, "object member", *span))?;
                set(values, *destination, taken);
            }
            Instruction::RunAs {
                object,
                class,
                span,
            } => self.run_as(value(values, *object, *span)?, class),
            Instruction::EndBinding { symbol, span } => {
                let frame = self
                    .ownership_frames
                    .last_mut()
                    .expect("instruction executes in an ownership frame");
                if !frame.released_symbols.insert(*symbol) {
                    return Err(runtime_error(
                        bn_diag::DiagId::DOUBLE_RELEASE,
                        bn_diag::trap_texts::BINDING_ALREADY_RELEASED,
                        *span,
                    ));
                }
                if self.call_depth == 0
                    && let Some(captured) = &mut self.session_captured_symbols
                {
                    captured.remove(symbol);
                }
            }
            Instruction::Constant {
                destination,
                value: constant,
                ty,
                span,
            } => {
                // SSA: only this instruction writes `destination`, and no
                // instruction changes a scalar, a text or a name in place
                // (`get_mut` reaches records and objects only), so a slot
                // set earlier in this frame already holds the constant. A
                // loop parses and allocates it once.
                if values.get(*destination).is_none() {
                    set(values, *destination, constant_value(constant, ty, *span)?);
                }
            }
            Instruction::Default {
                destination,
                ty,
                dimensions,
                dynamic_dimensions,
                span,
            } => {
                let mut evaluated = Vec::new();
                let mut dynamics = dynamic_dimensions.iter();
                if let Type::Vector {
                    dimensions: declared,
                    ..
                } = ty
                {
                    for dimension in declared {
                        if *dimension != u64::MAX {
                            evaluated.push(super::overflow::vector_length(*dimension, *span)?);
                            continue;
                        }
                        let dynamic = dynamics.next().ok_or_else(|| {
                            runtime_error(
                                bn_diag::DiagId::UNINITIALIZED_VALUE,
                                "vector dimension is unavailable",
                                *span,
                            )
                        })?;
                        let value = integer(
                            values.get(*dynamic).ok_or_else(|| {
                                runtime_error(
                                    bn_diag::DiagId::UNINITIALIZED_VALUE,
                                    "vector dimension is unavailable",
                                    *span,
                                )
                            })?,
                            *span,
                        )?
                        .0;
                        let dimension = u64::try_from(value).map_err(|_| {
                            runtime_error(
                                if value < 0 {
                                    bn_diag::DiagId::INVALID_VECTOR_DIMENSION
                                } else {
                                    bn_diag::DiagId::NUMERIC_OVERFLOW
                                },
                                "vector dimension must be a non-negative size",
                                *span,
                            )
                        })?;
                        evaluated.push(super::overflow::vector_length(dimension, *span)?);
                    }
                } else {
                    evaluated = dimensions.to_vec();
                    for dimension in dynamic_dimensions {
                        let value = integer(
                            values.get(*dimension).ok_or_else(|| {
                                runtime_error(
                                    bn_diag::DiagId::UNINITIALIZED_VALUE,
                                    "vector dimension is unavailable",
                                    *span,
                                )
                            })?,
                            *span,
                        )?
                        .0;
                        let dimension = u64::try_from(value).map_err(|_| {
                            runtime_error(
                                if value < 0 {
                                    bn_diag::DiagId::INVALID_VECTOR_DIMENSION
                                } else {
                                    bn_diag::DiagId::NUMERIC_OVERFLOW
                                },
                                "vector dimension must be a non-negative size",
                                *span,
                            )
                        })?;
                        evaluated.push(super::overflow::vector_length(dimension, *span)?);
                    }
                }
                set(
                    values,
                    *destination,
                    self.default_value(ty, &evaluated, *span)?,
                );
            }
            Instruction::Phi { span, .. } => {
                return Err(runtime_error(
                    bn_diag::DiagId::INVALID_IR,
                    "Phi must be resolved by the executor control-flow loop",
                    *span,
                ));
            }
            Instruction::Load {
                destination,
                symbol,
                span,
                ..
            } => {
                let (released, weak) = self
                    .ownership_frames
                    .last()
                    .map_or((false, false), |frame| {
                        (frame.is_released(*symbol), frame.is_weak(*symbol))
                    });
                if released {
                    return Err(runtime_error(
                        bn_diag::DiagId::USE_AFTER_RELEASE,
                        "binding was released",
                        *span,
                    ));
                }
                if self.emitter.is_none()
                    && !weak
                    && let Some(loaded) = symbols.get(*symbol)
                {
                    match loaded {
                        Value::Integer(i, k) => {
                            values.set_int(*destination, *i, *k);
                            return Ok(());
                        }
                        Value::Float(f, k) => {
                            values.set_float(*destination, *f, *k);
                            return Ok(());
                        }
                        Value::Boolean(b) => {
                            values.set_bool(*destination, *b);
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                let loaded = symbols.get(*symbol).cloned().ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        "binding has no value",
                        *span,
                    )
                })?;
                if let Some(emitter) = self.emitter.as_deref_mut() {
                    emitter.emit(&Event::VariableRead {
                        name: format!("symbol#{}", symbol.value()),
                        value: format!("{loaded:?}"),
                        depth: self.call_depth,
                        span: *span,
                    });
                }
                let loaded = if weak { self.weak_read(loaded) } else { loaded };
                set(values, *destination, loaded);
            }
            Instruction::Store {
                symbol,
                value: source,
                previous,
                ty,
                span,
            } => {
                let source_val = value(values, *source, *span)?;
                if self.emitter.is_none()
                    && previous.is_none()
                    && let (Value::Integer(i, ik), Type::Integer(tk)) = (source_val, ty)
                    && ik == tk
                {
                    let (val, kind) = (*i, *ik);
                    if self.call_depth == 0
                        && let Some(captured) = &mut self.session_captured_symbols
                    {
                        captured.insert(*symbol, Value::Integer(val, kind));
                    }
                    symbols.set_int(*symbol, val, kind);
                    self.ownership_frames
                        .last_mut()
                        .expect("instruction executes in an ownership frame")
                        .clear_released(*symbol);
                    return Ok(());
                }
                let stored = self.coerce_to(source_val.clone(), ty, *span)?;
                if matches!(ty, Type::Vector { .. })
                    && let (Some(Value::Vector(previous)), Value::Vector(next)) =
                        (symbols.get(*symbol), &stored)
                    && previous.len() != next.len()
                {
                    return Err(Diagnostic::vector_assignment_length(*span));
                }
                if let Some(emitter) = self.emitter.as_deref_mut() {
                    emitter.emit(&Event::VariableWrite {
                        name: format!("symbol#{}", symbol.value()),
                        new_value: format!("{stored:?}"),
                        depth: self.call_depth,
                        span: *span,
                    });
                }
                // The value moves into the binding; only a REPL session that
                // captures top-level bindings needs a second copy.
                if self.call_depth == 0
                    && let Some(captured) = &mut self.session_captured_symbols
                {
                    captured.insert(*symbol, stored.clone());
                }
                let replaced = symbols.insert(*symbol, stored).unwrap_or(Value::Null);
                if let Some(previous) = previous {
                    set(values, *previous, replaced);
                }
                self.ownership_frames
                    .last_mut()
                    .expect("instruction executes in an ownership frame")
                    .clear_released(*symbol);
            }
            Instruction::Copy {
                destination,
                source,
                ty,
                span,
            } => {
                let copied = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                set(values, *destination, copied);
            }
            Instruction::Unary {
                destination,
                operator,
                operand,
                ty,
                span,
            } => {
                let result = unary(*operator, value(values, *operand, *span)?, ty, *span)?;
                set(values, *destination, result);
            }
            Instruction::Binary {
                destination,
                operator,
                left,
                right,
                ty,
                span,
            } => {
                let left_value = value(values, *left, *span)?;
                let right_value = value(values, *right, *span)?;
                // Fast path: two integer operands whose result is INT32, INT64,
                // or BOOLEAN. A result that overflows falls back to the general
                // path, which reports the diagnostic.
                if let (Value::Integer(l, _), Value::Integer(r, _)) = (left_value, right_value) {
                    if let Type::Integer(
                        kind @ (bn_types::IntegerType::Int32 | bn_types::IntegerType::Int64),
                    ) = *ty
                        && let Some(result) = fast_integer(*operator, *l, *r, kind)
                    {
                        values.set_int(*destination, i128::from(result), kind);
                        return Ok(());
                    }
                    if matches!(ty, Type::Boolean) {
                        let cmp = match operator {
                            BinaryOp::Less => Some(*l < *r),
                            BinaryOp::LessEqual => Some(*l <= *r),
                            BinaryOp::Greater => Some(*l > *r),
                            BinaryOp::GreaterEqual => Some(*l >= *r),
                            BinaryOp::Assign => Some(*l == *r),
                            BinaryOp::NotEqual => Some(*l != *r),
                            _ => None,
                        };
                        if let Some(b) = cmp {
                            values.set_bool(*destination, b);
                            return Ok(());
                        }
                    }
                }
                let pointer_len = if let Value::Pointer { handle, .. } = left_value {
                    Some(self.memory.len(*handle, *span)? as u64)
                } else {
                    None
                };
                let running = (*operator == bn_ir::BinaryOp::Is)
                    .then(|| self.as_it_runs(left_value))
                    .flatten();
                let result = binary(
                    *operator,
                    running.as_ref().unwrap_or(left_value),
                    right_value,
                    ty,
                    *span,
                    self.module,
                    pointer_len,
                )?;
                set(values, *destination, result);
            }
            Instruction::Cast {
                destination,
                value: source,
                ty,
                span,
            } => {
                let result = cast(value(values, *source, *span)?.clone(), ty, *span)?;
                set(values, *destination, result);
            }
            Instruction::Call {
                destination,
                callee,
                arguments,
                ty,
                span,
            } => {
                let Value::Function(name) = value(values, *callee, *span)? else {
                    return Err(super::super::type_mismatch(
                        "FUNCTION",
                        "non-callable value",
                        "function call",
                        *span,
                    ));
                };
                let result = if let Some(result) =
                    super::borrowed_intrinsic(name, arguments, values, *span)
                {
                    result?
                } else {
                    let name = std::sync::Arc::clone(name);
                    self.call_named_from_slots(&name, arguments, values, *span)?
                };
                // A call that stopped returns nothing; only the STOP path of
                // the IR sees its result (0.7.md, "`STOP`").
                let result = if self.stop_code.is_some() {
                    result
                } else {
                    self.coerce_to(result, ty, *span)?
                };
                set(values, *destination, result);
            }
            Instruction::DispatchSubmit {
                destination,
                callee,
                queue,
                task,
                arguments,
                ty,
                span,
            } => {
                let task_name = match value(values, *task, *span)? {
                    Value::Function(name) => Some(std::sync::Arc::clone(name)),
                    _ => None,
                };
                let task_args = arguments
                    .iter()
                    .map(|id| value(values, *id, *span).cloned())
                    .collect::<Result<Vec<_>, _>>()?;
                if let (Some(callee_id), Some(queue_id)) = (callee, queue) {
                    let callee_name = match value(values, *callee_id, *span)? {
                        Value::Function(name) => Some(std::sync::Arc::clone(name)),
                        _ => None,
                    };
                    if let (Some(callee_name), Some(task_name)) = (callee_name, task_name) {
                        let queue_val = value(values, *queue_id, *span)?.clone();
                        if let Some(outcome) = self.call_library_async(
                            &callee_name,
                            &queue_val,
                            &task_name,
                            task_args,
                            *span,
                        ) {
                            set(values, *destination, outcome?);
                            return Ok(());
                        }
                    }
                    let call = Instruction::Call {
                        destination: *destination,
                        callee: *callee_id,
                        arguments: std::iter::once(*queue_id)
                            .chain(std::iter::once(*task))
                            .chain(arguments.iter().copied())
                            .collect(),
                        ty: ty.clone(),
                        span: *span,
                    };
                    self.instruction(&call, symbols, values)?;
                } else if let Some(task_name) = task_name {
                    let outcome = self.call_core_async(&task_name, task_args, *span);
                    set(values, *destination, outcome);
                } else {
                    return Err(crate::runtime_error(
                        bn_diag::DiagId::FUNCTION_NOT_FOUND,
                        bn_catalog::text("frontend", "msg.async_requires_named_target"),
                        *span,
                    ));
                }
            }
            Instruction::DispatchAwait {
                destination,
                ticket,
                timeout,
                ty,
                span,
            } => {
                let ticket_val = value(values, *ticket, *span)?.clone();
                let timeout_val = value(values, *timeout, *span)?.clone();
                // A core `Task` belongs to no library.
                let outcome = match self.call_library_await(&ticket_val, &timeout_val, ty, *span) {
                    Some(outcome) => outcome,
                    None => self.call_core_await(&ticket_val, &timeout_val, ty, *span),
                };
                self.drain_async_outputs();
                set(values, *destination, outcome?);
            }
            Instruction::Input {
                destination,
                prompt,
                ty,
                span,
            } => {
                bn_rt::keyboard_abi::restore_process_keyboard();
                if let Some(prompt) = prompt {
                    write!(self.output, "{}", render(value(values, *prompt, *span)?)).map_err(
                        |error| {
                            runtime_error(
                                bn_diag::DiagId::OUTPUT_ERROR,
                                bn_rt::cannot_write_output(&error),
                                *span,
                            )
                        },
                    )?;
                }
                self.output.flush().map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::OUTPUT_ERROR,
                        format!("cannot flush output: {error}"),
                        *span,
                    )
                })?;
                let mut line = String::new();
                let count = self.input.read_line(&mut line).map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::INPUT_ERROR,
                        bn_rt::cannot_read_input(&error),
                        *span,
                    )
                })?;
                let result = if count == 0 {
                    if *ty == Type::String {
                        Value::String(shared_string(String::new()))
                    } else {
                        Value::EndOfFile
                    }
                } else {
                    while matches!(line.as_bytes().last(), Some(b'\n' | b'\r')) {
                        line.pop();
                    }
                    Value::String(shared_string(line))
                };
                set(values, *destination, result);
            }
            Instruction::Vector {
                destination,
                values: elements,
                ty,
                span,
            } => {
                // Each element takes the vector's element type (`[4, 6000000000]`
                // of an `INT64[2]` holds two `INT64`), as `bnc` stores it.
                let element_type = match ty {
                    Type::Vector { element, .. }
                        if matches!(element.as_ref(), Type::Integer(_) | Type::Float(_)) =>
                    {
                        Some(element.as_ref())
                    }
                    _ => None,
                };
                let vector = elements
                    .iter()
                    .map(|element| {
                        let item = value(values, *element, *span)?.clone();
                        match element_type {
                            // A row of a multidimensional literal stays as built.
                            Some(element_type)
                                if matches!(item, Value::Integer(..) | Value::Float(..)) =>
                            {
                                self.coerce_to(item, element_type, *span)
                            }
                            _ => Ok(item),
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                set(values, *destination, Value::vector(vector));
            }
            Instruction::Index {
                destination,
                object,
                index,
                span,
                ..
            } => {
                let index = integer(value(values, *index, *span)?, *span)?.0;
                let element = self.index_value(value(values, *object, *span)?, index, *span)?;
                set(values, *destination, element);
            }
            Instruction::Member {
                destination,
                object,
                member,
                span,
                ..
            } => {
                let bn_ir::MemberRef { field, name, .. } = &**member;
                let member =
                    self.member_of(value(values, *object, *span)?, name, field.as_ref(), *span)?;
                set(values, *destination, member);
            }
            Instruction::SetIndex {
                previous,
                symbol,
                indices,
                value: source,
                ty,
                span,
            } => {
                let indices = indices
                    .iter()
                    .map(|index| Ok(integer(value(values, *index, *span)?, *span)?.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let target = symbols.get(*symbol).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        "binding has no value",
                        *span,
                    )
                })?;
                let replaced = match previous {
                    Some(_) => Some(self.element_at(target, &indices, *span)?),
                    None => None,
                };
                let target = symbols.get_mut(*symbol).expect("binding was just read");
                self.set_index(target, &indices, stored, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetMemberIndex {
                previous,
                object,
                member,
                indices,
                value: source,
                ty,
                span,
                ..
            } => {
                let bn_ir::MemberRef { field, name, .. } = &**member;
                let indices = indices
                    .iter()
                    .map(|index| Ok(integer(value(values, *index, *span)?, *span)?.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let source = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let replaced = match previous {
                    Some(_) => {
                        let member = self.member_of(
                            value(values, *object, *span)?,
                            name,
                            field.as_ref(),
                            *span,
                        )?;
                        Some(self.element_at(&member, &indices, *span)?)
                    }
                    None => None,
                };
                self.set_member_index_value(
                    values,
                    *object,
                    name,
                    field.as_ref(),
                    &indices,
                    source,
                    *span,
                )?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetFieldIndex {
                previous,
                symbol,
                target,
                indices,
                value: source,
                ty,
                span,
                ..
            } => {
                let bn_ir::FieldPath { path, fields, .. } = &**target;
                let indices = indices
                    .iter()
                    .map(|index| Ok(integer(value(values, *index, *span)?, *span)?.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let source = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let fields = fields.as_deref().ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "field path store lacks resolved fields",
                        *span,
                    )
                })?;
                let root = symbols.get(*symbol).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        "binding has no value",
                        *span,
                    )
                })?;
                let replaced = match previous {
                    Some(_) => {
                        let field = self.field_at(root, fields, *span)?;
                        Some(self.element_at(&field, &indices, *span)?)
                    }
                    None => None,
                };
                let target = symbols.get_mut(*symbol).expect("binding was just read");
                self.set_field_index_path(target, path, fields, &indices, source, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::Length {
                destination,
                vector,
                span,
            } => {
                let length = match value(values, *vector, *span)? {
                    Value::Vector(elements) => integer_from_count(elements.len(), *span)?,
                    Value::String(text) => integer_from_count(text.chars().count(), *span)?,
                    Value::HostArgs => integer_from_count(self.host.arguments.len(), *span)?,
                    Value::Pointer { handle, .. } => {
                        integer_from_count(self.memory.len(*handle, *span)?, *span)?
                    }
                    Value::Null => {
                        return Err(runtime_error(
                            bn_diag::DiagId::NULL_POINTER_ACCESS,
                            "cannot read the length of a NULL pointer",
                            *span,
                        ));
                    }
                    Value::Integer(_, _) | Value::Float(_, _) => {
                        Value::Integer(1, IntegerType::Int32)
                    }
                    _ => {
                        return Err(super::super::type_mismatch(
                            "length-bearing value",
                            "value without length",
                            "LEN",
                            *span,
                        ));
                    }
                };
                set(values, *destination, length);
            }
            Instruction::SizeOf {
                destination,
                value: source,
                span,
            } => {
                let size = self.size_of_value(value(values, *source, *span)?, *span)?;
                set(values, *destination, size);
            }
            Instruction::Print {
                values: printed,
                stream,
                span,
            } => self.print_line(printed, *stream, values, *span)?,
            Instruction::ClearScreen { console, span } => {
                require_console(value(values, *console, *span)?, *span)?;
                write!(self.output, "\x1b[2J\x1b[H").map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::OUTPUT_ERROR,
                        bn_rt::cannot_write_output(&error),
                        *span,
                    )
                })?;
            }
            Instruction::Beep { console, span } => {
                require_console(value(values, *console, *span)?, *span)?;
                write!(self.output, "\x07").map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::OUTPUT_ERROR,
                        bn_rt::cannot_write_output(&error),
                        *span,
                    )
                })?;
            }
            Instruction::Allocate {
                destination,
                type_name,
                arguments,
                ty,
                span,
                ..
            } => {
                let allocated = match ty {
                    Type::Pointer { element, .. } => {
                        self.allocate_region(element, arguments, values, *span)?
                    }
                    Type::Named(name) if name == "Error" => {
                        let [domain, code, operation, message, cause] = arguments.as_ref() else {
                            return Err(runtime_error(
                                bn_diag::DiagId::INVALID_IR,
                                bn_catalog::text("frontend", "msg.error_signature"),
                                *span,
                            ));
                        };
                        let field = |id| match value(values, id, *span)? {
                            Value::String(text) => Ok(text),
                            _ => Err(runtime_error(
                                bn_diag::DiagId::INVALID_IR,
                                bn_catalog::text("frontend", "msg.error_signature"),
                                *span,
                            )),
                        };
                        let (number, _) = integer(value(values, *code, *span)?, *span)?;
                        let number = i32::try_from(number).unwrap_or_default();
                        let fields = [
                            field(*domain)?,
                            field(*operation)?,
                            field(*message)?,
                            field(*cause)?,
                        ];
                        if !bn_types::error_codes::valid_arguments(
                            number,
                            fields.map(AsRef::as_ref),
                        ) {
                            return Err(runtime_error(
                                bn_diag::DiagId::INVALID_ERROR_ARGUMENT,
                                bn_catalog::text("frontend", "msg.error_arguments"),
                                *span,
                            ));
                        }
                        let [domain, operation, message, cause] = fields;
                        Value::domain_error(
                            std::sync::Arc::clone(domain),
                            number,
                            std::sync::Arc::clone(operation),
                            std::sync::Arc::clone(message),
                            std::sync::Arc::clone(cause),
                        )
                    }
                    _ if is_host_file_type(type_name) => {
                        self.host_allocate("FileSystem", "File", *span)?
                    }
                    _ if self.library_type(type_name).is_some() => {
                        let constructor_arguments = arguments
                            .iter()
                            .map(|argument| value(values, *argument, *span).cloned())
                            .collect::<Result<Vec<_>, _>>()?;
                        match self.allocate_from_library(type_name, &constructor_arguments, *span) {
                            Some(allocated) => allocated?,
                            None => self.allocate_heap_object(type_name, *span)?,
                        }
                    }
                    _ => self.allocate_heap_object(type_name, *span)?,
                };
                set(values, *destination, allocated);
            }
            Instruction::Release {
                value: released,
                span,
                ..
            } => {
                let target = value(values, *released, *span)?.clone();
                self.release_value(target, *span)?;
            }
            Instruction::SetMember {
                previous,
                object,
                member,
                value: source,
                ty,
                span,
                ..
            } => {
                let bn_ir::MemberRef { field, name, .. } = &**member;
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let replaced = match previous {
                    Some(_) => Some(self.member_of(
                        value(values, *object, *span)?,
                        name,
                        field.as_ref(),
                        *span,
                    )?),
                    None => None,
                };
                self.set_member_value(values, *object, name, field.as_ref(), stored, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetField {
                previous,
                symbol,
                target,
                value: source,
                ty,
                span,
                ..
            } => {
                let bn_ir::FieldPath { path, fields, .. } = &**target;
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let fields = fields.as_deref().ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "field path store lacks resolved fields",
                        *span,
                    )
                })?;
                let root = symbols.get(*symbol).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        "binding has no value",
                        *span,
                    )
                })?;
                let replaced = match previous {
                    Some(_) => Some(self.field_at(root, fields, *span)?),
                    None => None,
                };
                let target = symbols.get_mut(*symbol).expect("binding was just read");
                self.set_field_path(target, path, fields, stored, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::EnsureClass { class, span } => self.ensure_class(class, *span)?,
            Instruction::LoadStatic {
                destination,
                target,
                span,
                ..
            } => {
                let bn_ir::StaticRef { class, field } = &**target;
                let loaded = self.statics.get(class, field).cloned();
                let loaded = loaded.ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        format!("STATIC {class}.{field} has no value"),
                        *span,
                    )
                })?;
                let loaded = if self.module.static_is_weak(class, field) {
                    self.weak_read(loaded)
                } else {
                    loaded
                };
                set(values, *destination, loaded);
            }
            Instruction::StoreStatic {
                previous,
                value: source,
                ty,
                span,
                target,
            } => {
                let bn_ir::StaticRef { class, field } = &**target;
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let replaced = self
                    .statics
                    .insert(class, field, stored)
                    .unwrap_or(Value::Null);
                if let Some(previous) = previous {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetStaticIndex {
                previous,
                indices,
                value: source,
                ty,
                span,
                target,
            } => {
                let bn_ir::StaticRef { class, field } = &**target;
                let indices = indices
                    .iter()
                    .map(|index| Ok(integer(value(values, *index, *span)?, *span)?.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let source = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                // Taken out of the table, so a vector the static alone holds is
                // written in place instead of copied whole; it always goes back.
                let mut target = self.statics.remove(class, field).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        format!("STATIC {class}.{field} has no value"),
                        *span,
                    )
                })?;
                let written = previous
                    .map_or(Ok(()), |previous| {
                        self.element_at(&target, &indices, *span)
                            .map(|replaced| set(values, previous, replaced))
                    })
                    .and_then(|()| self.set_index(&mut target, &indices, source, *span));
                self.statics.insert(class, field, target);
                written?;
            }
        }
        Ok(())
    }
}
