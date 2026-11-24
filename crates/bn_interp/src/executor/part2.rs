#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    pub fn instruction(
        &mut self,
        instruction: &Instruction,
        symbols: &mut IdMap<SymbolId, Value>,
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
                let taken = symbols.remove(symbol).unwrap_or(Value::Null);
                set(values, *destination, taken);
            }
            Instruction::TakeMember {
                destination,
                object,
                field,
                name,
                span,
                ..
            } => {
                let Value::Object { handle, .. } = value(values, *object, *span)? else {
                    return Err(runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "TakeMember needs an object",
                        *span,
                    ));
                };
                let handle = *handle;
                let slot = super::part11::field_slot(field.as_ref(), *span)?;
                let taken = self
                    .objects
                    .get_mut(handle, 0, *span)?
                    .fields
                    .get_mut(slot)
                    .map(|field| std::mem::replace(field, Value::Null))
                    .ok_or_else(|| super::super::name_not_found(name, "object member", *span))?;
                set(values, *destination, taken);
            }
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
                let mut evaluated = dimensions.clone();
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
                    let dimension = usize::try_from(value).map_err(|_| {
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
                    evaluated.push(dimension);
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
                    && let Some(loaded) = symbols.get(symbol)
                {
                    match loaded {
                        Value::Integer(i, k) => {
                            set(values, *destination, Value::Integer(*i, *k));
                            return Ok(());
                        }
                        Value::Float(f, k) => {
                            set(values, *destination, Value::Float(*f, *k));
                            return Ok(());
                        }
                        Value::Boolean(b) => {
                            set(values, *destination, Value::Boolean(*b));
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                let loaded = symbols.get(symbol).cloned().ok_or_else(|| {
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
                if self.session_restored_symbols.remove(symbol) {
                    return Ok(());
                }
                let source_val = value(values, *source, *span)?;
                if self.emitter.is_none()
                    && previous.is_none()
                    && let (Value::Integer(i, ik), Type::Integer(tk)) = (source_val, ty)
                    && ik == tk
                {
                    let stored = Value::Integer(*i, *ik);
                    if self.call_depth == 0
                        && let Some(captured) = &mut self.session_captured_symbols
                    {
                        captured.insert(*symbol, stored.clone());
                    }
                    symbols.insert(*symbol, stored);
                    self.ownership_frames
                        .last_mut()
                        .expect("instruction executes in an ownership frame")
                        .released_symbols
                        .remove(symbol);
                    return Ok(());
                }
                let stored = self.coerce_to(source_val.clone(), ty, *span)?;
                if let (Some(Value::Vector(previous)), Value::Vector(next)) =
                    (symbols.get(symbol), &stored)
                    && previous.len() != next.len()
                {
                    return Err(runtime_error(
                        bn_diag::DiagId::VECTOR_LENGTH_MISMATCH,
                        "assigned vector length differs from the declared length",
                        *span,
                    ));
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
                    .released_symbols
                    .remove(symbol);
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
                let result = unary(operator, value(values, *operand, *span)?, ty, *span)?;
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
                if let (
                    Value::Integer(l, bn_types::IntegerType::Int64),
                    Value::Integer(r, bn_types::IntegerType::Int64),
                ) = (left_value, right_value)
                {
                    if matches!(ty, Type::Integer(bn_types::IntegerType::Int64))
                        && let (Ok(l64), Ok(r64)) = (i64::try_from(*l), i64::try_from(*r))
                    {
                        match operator.as_str() {
                            "Plus" => {
                                if let Some(res) = l64.checked_add(r64) {
                                    set(
                                        values,
                                        *destination,
                                        Value::Integer(
                                            i128::from(res),
                                            bn_types::IntegerType::Int64,
                                        ),
                                    );
                                    return Ok(());
                                }
                            }
                            "Percent" if r64 != 0 => {
                                let res = l64.rem_euclid(r64);
                                set(
                                    values,
                                    *destination,
                                    Value::Integer(i128::from(res), bn_types::IntegerType::Int64),
                                );
                                return Ok(());
                            }
                            "Minus" => {
                                if let Some(res) = l64.checked_sub(r64) {
                                    set(
                                        values,
                                        *destination,
                                        Value::Integer(
                                            i128::from(res),
                                            bn_types::IntegerType::Int64,
                                        ),
                                    );
                                    return Ok(());
                                }
                            }
                            "Star" => {
                                if let Some(res) = l64.checked_mul(r64) {
                                    set(
                                        values,
                                        *destination,
                                        Value::Integer(
                                            i128::from(res),
                                            bn_types::IntegerType::Int64,
                                        ),
                                    );
                                    return Ok(());
                                }
                            }
                            _ => {}
                        }
                    }
                    if matches!(ty, Type::Boolean) {
                        let cmp = match operator.as_str() {
                            "Less" => Some(*l < *r),
                            "LessEqual" => Some(*l <= *r),
                            "Greater" => Some(*l > *r),
                            "GreaterEqual" => Some(*l >= *r),
                            "Assign" => Some(*l == *r),
                            "NotEqual" => Some(*l != *r),
                            _ => None,
                        };
                        if let Some(b) = cmp {
                            set(values, *destination, Value::Boolean(b));
                            return Ok(());
                        }
                    }
                }
                let pointer_len = if let Value::Pointer { handle, .. } = left_value {
                    Some(
                        u64::try_from(self.memory.len(*handle, *span)?).map_err(|_| {
                            runtime_error(
                                bn_diag::DiagId::POINTER_LENGTH_MISMATCH,
                                bn_diag::trap_texts::POINTER_LENGTH_HOST,
                                *span,
                            )
                        })?,
                    )
                } else {
                    None
                };
                let result = binary(
                    operator,
                    left_value,
                    right_value,
                    ty,
                    *span,
                    &self.module.class_model,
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
                // the IR sees its result (0.6.md, "`STOP`").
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
                callee,
                ticket,
                timeout,
                ty,
                span,
            } => {
                let ticket_val = value(values, *ticket, *span)?.clone();
                let timeout_val = value(values, *timeout, *span)?.clone();
                if let Some(callee_id) = callee {
                    if let Value::Function(callee_name) = value(values, *callee_id, *span)? {
                        let callee_name = std::sync::Arc::clone(callee_name);
                        if let Some(outcome) = self.call_library_await(
                            &callee_name,
                            &ticket_val,
                            &timeout_val,
                            ty,
                            *span,
                        ) {
                            self.drain_async_outputs();
                            set(values, *destination, outcome?);
                            return Ok(());
                        }
                    }
                    let call = Instruction::Call {
                        destination: *destination,
                        callee: *callee_id,
                        arguments: vec![*ticket, *timeout],
                        ty: ty.clone(),
                        span: *span,
                    };
                    self.instruction(&call, symbols, values)?;
                } else {
                    let outcome = self.call_core_await(&ticket_val, &timeout_val, ty, *span)?;
                    self.drain_async_outputs();
                    set(values, *destination, outcome);
                }
            }
            Instruction::Input {
                destination,
                prompt,
                ty,
                span,
            } => {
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
                    self.output.flush().map_err(|error| {
                        runtime_error(
                            bn_diag::DiagId::OUTPUT_ERROR,
                            format!("cannot flush output: {error}"),
                            *span,
                        )
                    })?;
                }
                let mut line = String::new();
                let count = self.input.read_line(&mut line).map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::INPUT_ERROR,
                        format!("cannot read input: {error}"),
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
                field,
                name,
                span,
                ..
            } => {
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
                let target = symbols.get(symbol).ok_or_else(|| {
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
                let target = symbols.get_mut(symbol).expect("binding was just read");
                self.set_index(target, &indices, stored, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetMemberIndex {
                previous,
                object,
                field,
                name,
                indices,
                value: source,
                ty,
                span,
                ..
            } => {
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
                path,
                fields,
                indices,
                value: source,
                ty,
                span,
                ..
            } => {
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
                let root = symbols.get(symbol).ok_or_else(|| {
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
                let target = symbols.get_mut(symbol).expect("binding was just read");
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
                span,
            } => {
                for (index, printed) in printed.iter().enumerate() {
                    if index > 0 {
                        write!(self.output, " ").map_err(|error| {
                            runtime_error(
                                bn_diag::DiagId::OUTPUT_ERROR,
                                bn_rt::cannot_write_output(&error),
                                *span,
                            )
                        })?;
                    }
                    write!(self.output, "{}", render(value(values, *printed, *span)?)).map_err(
                        |error| {
                            runtime_error(
                                bn_diag::DiagId::OUTPUT_ERROR,
                                bn_rt::cannot_write_output(&error),
                                *span,
                            )
                        },
                    )?;
                }
                writeln!(self.output).map_err(|error| {
                    runtime_error(
                        bn_diag::DiagId::OUTPUT_ERROR,
                        bn_rt::cannot_write_output(&error),
                        *span,
                    )
                })?;
            }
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
                field,
                name,
                value: source,
                ty,
                span,
                ..
            } => {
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
                path,
                fields,
                value: source,
                ty,
                span,
                ..
            } => {
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let fields = fields.as_deref().ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "field path store lacks resolved fields",
                        *span,
                    )
                })?;
                let root = symbols.get(symbol).ok_or_else(|| {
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
                let target = symbols.get_mut(symbol).expect("binding was just read");
                self.set_field_path(target, path, fields, stored, *span)?;
                if let (Some(previous), Some(replaced)) = (previous, replaced) {
                    set(values, *previous, replaced);
                }
            }
            Instruction::EnsureClass { class, span } => self.ensure_class(class, *span)?,
            Instruction::LoadStatic {
                destination,
                class,
                field,
                span,
                ..
            } => {
                let loaded = self.statics.get(&(class.clone(), field.clone())).cloned();
                let loaded = loaded.ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        format!("STATIC {class}.{field} has no value"),
                        *span,
                    )
                })?;
                set(values, *destination, loaded);
            }
            Instruction::StoreStatic {
                previous,
                class,
                field,
                value: source,
                ty,
                span,
            } => {
                let stored = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let replaced = self
                    .statics
                    .insert((class.clone(), field.clone()), stored)
                    .unwrap_or(Value::Null);
                if let Some(previous) = previous {
                    set(values, *previous, replaced);
                }
            }
            Instruction::SetStaticIndex {
                previous,
                class,
                field,
                indices,
                value: source,
                ty,
                span,
            } => {
                let indices = indices
                    .iter()
                    .map(|index| Ok(integer(value(values, *index, *span)?, *span)?.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let source = self.coerce_to(value(values, *source, *span)?.clone(), ty, *span)?;
                let key = (class.clone(), field.clone());
                let mut target = self.statics.get(&key).cloned().ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::UNINITIALIZED_VALUE,
                        format!("STATIC {class}.{field} has no value"),
                        *span,
                    )
                })?;
                if let Some(previous) = previous {
                    let replaced = self.element_at(&target, &indices, *span)?;
                    set(values, *previous, replaced);
                }
                self.set_index(&mut target, &indices, source, *span)?;
                self.statics.insert(key, target);
            }
        }
        Ok(())
    }
}
