// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0.

#[allow(clippy::wildcard_imports)]
use super::*;

impl ExpressionLowering for Builder<'_> {
    fn expression(&mut self, expression: &Expression) -> Result<ValueId, Diagnostic> {
        crate::stack::guarded(|| self.expression_unguarded(expression))
    }
}

impl Builder<'_> {
    #[allow(clippy::too_many_lines)] // Expression alternatives mirror the syntax AST.
    fn expression_unguarded(&mut self, expression: &Expression) -> Result<ValueId, Diagnostic> {
        let ty = expression_type(self.model, expression)?;
        if let ExpressionKind::New {
            type_name,
            arguments,
        } = &expression.kind
        {
            return self.allocate(type_name, arguments, ty, expression.span);
        }
        if let ExpressionKind::Increment {
            target,
            delta,
            prefix,
        } = &expression.kind
        {
            return self.increment(target, *delta, *prefix, expression.span);
        }
        if let ExpressionKind::Vector { values } = &expression.kind
            && self.model.struct_fields_of(&ty).is_some()
        {
            return self.struct_literal(expression, values, &ty);
        }
        if let ExpressionKind::Cast { value, .. } = &expression.kind
            && matches!(ty, Type::Alternative(_))
        {
            // `AWAIT … AS T` names the result of the task and converts nothing.
            return self.expression(value);
        }
        let destination = self.value();
        if let Some(value) = folded_constant(expression, &ty) {
            self.emit(Instruction::Constant {
                destination,
                value,
                ty,
                span: expression.span,
            });
            return Ok(destination);
        }
        let instruction = match &expression.kind {
            ExpressionKind::Super => unreachable!("semantic analysis rejects bare SUPER"),
            ExpressionKind::Increment { .. } => unreachable!("handled above"),
            ExpressionKind::Literal(literal) => Instruction::Constant {
                destination,
                value: typed_literal_constant(literal, &ty),
                ty,
                span: expression.span,
            },
            ExpressionKind::Name { name } => {
                let symbol_id = self
                    .model
                    .expression(expression.id)
                    .and_then(|e| e.symbol_id);
                let is_constant = symbol_id
                    .is_some_and(|id| self.model.symbols.iter().any(|s| s.id == id && s.constant));
                let constant_value = self
                    .model
                    .module_constants
                    .get(&(self.module_id, name.clone()))
                    .or_else(|| {
                        self.model
                            .module_constants
                            .iter()
                            .find(|((_, n), _)| n == name)
                            .map(|(_, v)| v)
                    });
                if is_constant && let Some(value) = constant_value {
                    Instruction::Constant {
                        destination,
                        value: module_constant(value),
                        ty,
                        span: expression.span,
                    }
                } else if name == "SELF" {
                    if let Some((symbol, receiver_type)) = self.receiver.clone() {
                        Instruction::Load {
                            destination,
                            symbol,
                            ty: receiver_type,
                            span: expression.span,
                        }
                    } else {
                        Instruction::Load {
                            destination,
                            symbol: self.expression_symbol(expression)?,
                            ty,
                            span: expression.span,
                        }
                    }
                } else if matches!(ty, Type::Function { .. }) {
                    let qualified = format!("{}{name}", self.prefix);
                    if let Some(host_func) = self.model.host_aliases.get(name) {
                        Instruction::Constant {
                            destination,
                            value: Constant::Function(host_func.clone()),
                            ty,
                            span: expression.span,
                        }
                    } else if self.methods.contains(&qualified) {
                        Instruction::Constant {
                            destination,
                            value: Constant::Function(qualified),
                            ty,
                            span: expression.span,
                        }
                    } else {
                        Instruction::Load {
                            destination,
                            symbol: self.expression_symbol(expression)?,
                            ty,
                            span: expression.span,
                        }
                    }
                } else if ty == Type::HostConsole {
                    Instruction::Constant {
                        destination,
                        value: Constant::HostConsole,
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostArgs {
                    Instruction::Constant {
                        destination,
                        value: Constant::HostArgs,
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostClock {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.Clock".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostRandom {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.Random".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostFileSystem {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.FileSystem".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostNet {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.Net".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostExec {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.Exec".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostEnv {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type("HOST.Env".into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostConfig {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type(bn_types::HOST_CONFIG.into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostKeyboard {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type(bn_catalog::keyboard::CAPABILITY.into()),
                        ty,
                        span: expression.span,
                    }
                } else if ty == Type::HostNativeHandle {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type(bn_types::HOST_NATIVE_HANDLE.into()),
                        ty,
                        span: expression.span,
                    }
                } else if matches!(ty, Type::TypeName(_) | Type::Module(_)) {
                    Instruction::Constant {
                        destination,
                        value: Constant::Type(name.clone()),
                        ty,
                        span: expression.span,
                    }
                } else {
                    Instruction::Load {
                        destination,
                        symbol: self.expression_symbol(expression)?,
                        ty,
                        span: expression.span,
                    }
                }
            }
            ExpressionKind::Input { prompt } => {
                let prompt = prompt
                    .as_ref()
                    .map(|prompt| self.expression(prompt))
                    .transpose()?;
                Instruction::Input {
                    destination,
                    prompt,
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::HostCapability { name } => Instruction::Constant {
                destination,
                value: host_capability_constant(name, expression.span)?,
                ty,
                span: expression.span,
            },
            ExpressionKind::Length { operand } => {
                let operand_type = if matches!(operand.kind, ExpressionKind::HostCapability { ref name } if name == "Args")
                {
                    Type::HostArgs
                } else {
                    expression_type(self.model, operand)?
                };
                let value = if operand_type == Type::HostArgs {
                    let value = self.value();
                    self.emit(Instruction::Constant {
                        destination: value,
                        value: Constant::HostArgs,
                        ty: Type::HostArgs,
                        span: operand.span,
                    });
                    value
                } else {
                    self.expression(operand)?
                };
                if let Some(length) = static_len(&operand_type) {
                    Instruction::Constant {
                        destination,
                        value: Constant::Integer(length.to_string()),
                        ty: Type::Integer(crate::types::IntegerType::Int32),
                        span: expression.span,
                    }
                } else {
                    Instruction::Length {
                        destination,
                        vector: value,
                        span: expression.span,
                    }
                }
            }
            ExpressionKind::SizeOf { operand } => {
                let operand_type = expression_type(self.model, operand)?;
                let value = self.expression(operand)?;
                if let Some(size) = self.model.size_of(&operand_type) {
                    Instruction::Constant {
                        destination,
                        value: Constant::Integer(size.to_string()),
                        ty: Type::Integer(crate::types::IntegerType::Int32),
                        span: expression.span,
                    }
                } else {
                    Instruction::SizeOf {
                        destination,
                        value,
                        span: expression.span,
                    }
                }
            }
            ExpressionKind::TypeTest { .. } => {
                return Err(ir_error(
                    "type tests are lowered only as the right operand of IS",
                    expression.span,
                ));
            }
            ExpressionKind::Unary { operator, operand } => Instruction::Unary {
                destination,
                operator: bn_ir::UnaryOp::from_name(operator).ok_or_else(|| {
                    ir_error(
                        unknown_operator("msg.unknown_unary_operator", operator),
                        expression.span,
                    )
                })?,
                operand: self.expression(operand)?,
                ty,
                span: expression.span,
            },
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                if matches!(operator.as_str(), "AND" | "OR") && ty == Type::Boolean {
                    return self.short_circuit(destination, operator, left, right, expression.span);
                }
                let binary_op = bn_ir::BinaryOp::from_name(operator).ok_or_else(|| {
                    ir_error(
                        unknown_operator("msg.unknown_binary_operator", operator),
                        expression.span,
                    )
                })?;
                if let Some(tested) = crate::tested_names::tested_name(right) {
                    return self.named_test(destination, tested, left, right, expression.span);
                }
                let left = self.expression(left)?;
                let right = if binary_op == bn_ir::BinaryOp::Is {
                    self.type_test(right)?
                } else {
                    self.expression(right)?
                };
                Instruction::Binary {
                    destination,
                    operator: binary_op,
                    left,
                    right,
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::AsyncCoreSubmit { target, arguments } => {
                let task = self.expression(target)?;
                let mut args = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    args.push(self.expression(argument)?);
                }
                Instruction::DispatchSubmit {
                    destination,
                    callee: None,
                    queue: None,
                    task,
                    arguments: args.into(),
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::Await { handle, timeout } => {
                let ticket = self.expression(handle)?;
                let timeout = self.expression(timeout)?;
                Instruction::DispatchAwait {
                    destination,
                    ticket,
                    timeout,
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::Call { callee, arguments } => {
                if matches!(callee.kind, ExpressionKind::Super) {
                    let owner = self
                        .model
                        .expression(expression.id)
                        .and_then(|resolved| resolved.member_target.as_ref())
                        .and_then(|target| target.owner.clone())
                        .ok_or_else(|| {
                            ir_error("SUPER call has no resolved base class", expression.span)
                        })?;
                    let (receiver, receiver_type) = self
                        .receiver
                        .clone()
                        .ok_or_else(|| ir_error("SUPER call has no receiver", expression.span))?;
                    let receiver = self.load(receiver, receiver_type, expression.span);
                    let mut values = Vec::new();
                    for argument in arguments {
                        values.push(self.expression(argument)?);
                    }
                    self.emit_super_construction(&owner, receiver, values, expression.span);
                    self.emit_derived_fields(receiver, expression.span);
                    Instruction::Constant {
                        destination,
                        value: Constant::Null,
                        ty,
                        span: expression.span,
                    }
                } else {
                    // Only a standard library `Queue.Async` is a dispatch
                    // submission; any other `Async` is a call.
                    let dispatch_member = |member: &str, class: &str| match &callee.kind {
                        ExpressionKind::Member { object, name } if name == member => {
                            expression_type(self.model, object).is_ok_and(|ty| {
                                crate::semantic::is_dispatch_class(
                                    &ty,
                                    &self.model.standard_modules,
                                    class,
                                )
                            })
                        }
                        _ => false,
                    };
                    let is_async = dispatch_member("Async", "Queue");
                    let core_await_target = match &callee.kind {
                        ExpressionKind::Member { object, name }
                            if name == "Wait"
                                && expression_type(self.model, object)
                                    .is_ok_and(|ty| crate::semantic::is_core_task_type(&ty)) =>
                        {
                            Some(object.as_ref())
                        }
                        _ => None,
                    };
                    if let Some(target_expr) = core_await_target {
                        let [timeout_expr] = arguments.as_slice() else {
                            return Err(ir_error(
                                bn_catalog::text("frontend", "msg.await_invalid_operands"),
                                expression.span,
                            ));
                        };
                        let ticket = self.expression(target_expr)?;
                        let timeout = self.expression(timeout_expr)?;
                        Instruction::DispatchAwait {
                            destination,
                            ticket,
                            timeout,
                            ty,
                            span: expression.span,
                        }
                    } else if matches!(callee.kind, ExpressionKind::Name { ref name } if name == "TYPEOF")
                    {
                        let [argument] = arguments.as_slice() else {
                            return Err(ir_error("TYPEOF has invalid operands", expression.span));
                        };
                        let _ = self.expression(argument)?;
                        let argument_type = expression_type(self.model, argument)?;
                        Instruction::Constant {
                            destination,
                            value: Constant::String(crate::semantic::typeof_name(&argument_type)),
                            ty,
                            span: expression.span,
                        }
                    } else if matches!(callee.kind, ExpressionKind::Name { ref name } if name == "STR")
                    {
                        let [argument] = arguments.as_slice() else {
                            return Err(ir_error(
                                bn_catalog::text("frontend", "msg.str_invalid_operands"),
                                expression.span,
                            ));
                        };
                        Instruction::Cast {
                            destination,
                            value: self.expression(argument)?,
                            ty,
                            span: expression.span,
                        }
                    } else {
                        let (callee, arguments) = self.call_operands(callee, arguments)?;
                        if is_async {
                            let [queue, task, rest @ ..] = arguments.as_slice() else {
                                return Err(ir_error(
                                    "ASYNC submission has invalid operands",
                                    expression.span,
                                ));
                            };
                            Instruction::DispatchSubmit {
                                destination,
                                callee: Some(callee),
                                queue: Some(*queue),
                                task: *task,
                                arguments: rest.into(),
                                ty,
                                span: expression.span,
                            }
                        } else {
                            Instruction::Call {
                                destination,
                                callee,
                                arguments,
                                ty,
                                span: expression.span,
                            }
                        }
                    }
                }
            }
            ExpressionKind::Cast { value, .. } => Instruction::Cast {
                destination,
                value: self.expression(value)?,
                ty,
                span: expression.span,
            },
            ExpressionKind::Vector { values } => {
                let mut elements = values
                    .iter()
                    .map(|value| self.expression(value))
                    .collect::<Result<Vec<_>, _>>()?;
                // The vector takes an owned reference for each element.
                elements = elements
                    .into_iter()
                    .map(|element| self.owned_value(element, expression.span))
                    .collect();
                Instruction::Vector {
                    destination,
                    values: elements,
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::Index { object, index } => {
                let object = if matches!(object.kind, ExpressionKind::HostCapability { ref name } if name == "Args")
                {
                    let value = self.value();
                    self.emit(Instruction::Constant {
                        destination: value,
                        value: Constant::HostArgs,
                        ty: Type::HostArgs,
                        span: object.span,
                    });
                    value
                } else {
                    self.expression(object)?
                };
                Instruction::Index {
                    destination,
                    object,
                    index: self.expression(index)?,
                    ty,
                    span: expression.span,
                }
            }
            ExpressionKind::Member { object, name } => {
                let object_type = expression_type(self.model, object)?;
                if is_limits_constant_owner(self.model, &object_type)
                    && let Some(value) = math_constant(name)
                {
                    let _ = self.expression(object)?;
                    Instruction::Constant {
                        destination,
                        value,
                        ty,
                        span: expression.span,
                    }
                } else if let Some(value) = capability_constant(&object_type, name) {
                    let _ = self.expression(object)?;
                    Instruction::Constant {
                        destination,
                        value,
                        ty,
                        span: expression.span,
                    }
                } else if let Type::Module(module) = object_type
                    && let Some(value) = self.model.module_constants.get(&(module, name.clone()))
                {
                    let _ = self.expression(object)?;
                    Instruction::Constant {
                        destination,
                        value: module_constant(value),
                        ty,
                        span: expression.span,
                    }
                } else if matches!(ty, Type::Module(_)) {
                    // `EXPORT IMPORT path AS Alias` is a module value, not a
                    // static field of the importing module.
                    let _ = self.expression(object)?;
                    Instruction::Constant {
                        destination,
                        value: Constant::Type(name.clone()),
                        ty,
                        span: expression.span,
                    }
                } else {
                    let owner = self
                        .model
                        .expression(expression.id)
                        .and_then(|resolved| resolved.member_target.as_ref())
                        .and_then(|target| target.owner.clone())
                        .unwrap_or_default();
                    if matches!(ty, Type::Function { .. })
                        && let Some(function) = namespace_function(&object_type, name, &self.prefix)
                    {
                        let function =
                            if matches!(object_type, Type::TypeName(_)) && !owner.is_empty() {
                                if is_user_class_name(&owner) {
                                    format!("{}{}.{}", self.prefix, owner, name)
                                } else {
                                    format!("{owner}.{name}")
                                }
                            } else {
                                function
                            };
                        let _ = self.expression(object)?;
                        if user_class_name(&object_type).is_some() {
                            let class =
                                if owner.is_empty() || !matches!(object_type, Type::TypeName(_)) {
                                    static_class_name(&object_type, &self.prefix)
                                } else if is_user_class_name(&owner) {
                                    format!("{}{}", self.prefix, owner)
                                } else {
                                    owner
                                };
                            self.ensure_class(&class, expression.span);
                        }
                        Instruction::Constant {
                            destination,
                            value: Constant::Function(function),
                            ty,
                            span: expression.span,
                        }
                    } else if matches!(ty, Type::TypeName(_) | Type::ImportedTypeName { .. }) {
                        let _ = self.expression(object)?;
                        Instruction::Constant {
                            destination,
                            value: Constant::Type(name.clone()),
                            ty,
                            span: expression.span,
                        }
                    } else if is_namespace_type(&object_type) {
                        let class = if owner.is_empty() || !matches!(object_type, Type::TypeName(_))
                        {
                            static_class_name(&object_type, &self.prefix)
                        } else if is_user_class_name(&owner) {
                            format!("{}{}", self.prefix, owner)
                        } else {
                            owner
                        };
                        self.ensure_class(&class, expression.span);
                        let _ = self.expression(object)?;
                        Instruction::LoadStatic {
                            destination,
                            ty,
                            span: expression.span,
                            target: Box::new(bn_ir::StaticRef {
                                class,
                                field: name.clone(),
                            }),
                        }
                    } else {
                        Instruction::Member {
                            destination,
                            object: self.expression(object)?,
                            ty,
                            span: expression.span,
                            member: Box::new(bn_ir::MemberRef {
                                field: None,
                                name: name.clone(),
                                owner: self.resolved_member_owner(expression),
                            }),
                        }
                    }
                }
            }
            ExpressionKind::New { .. } => {
                return Err(ir_error(
                    "NEW is lowered as an allocation sequence",
                    expression.span,
                ));
            }
        };
        self.emit(instruction);
        Ok(destination)
    }

    /// `++t` / `t++` / `--t` / `t--` (0.6.1 S1'): the compound-assignment
    /// sequence of `t += 1` (checked `Plus`/`Minus`, then a store to the
    /// target) followed by the yield: prefix yields the new value, postfix
    /// the value read before the store. No IR instruction is added.
    fn increment(
        &mut self,
        target: &Expression,
        delta: i8,
        prefix: bool,
        span: Span,
    ) -> Result<ValueId, Diagnostic> {
        // The place is evaluated once: read and written through it (0.7.md,
        // "Evaluation order").
        let ty = expression_type(self.model, target)?;
        let place = self.resolve_place(target)?;
        let old = self.read_place_as(&place, target)?;
        let one = self.value();
        self.emit(Instruction::Constant {
            destination: one,
            value: if matches!(ty, Type::Float(_)) {
                Constant::Float("1.0".into())
            } else {
                Constant::Integer("1".into())
            },
            ty: ty.clone(),
            span,
        });
        let new = self.value();
        self.emit(Instruction::Binary {
            destination: new,
            operator: if delta > 0 {
                bn_ir::BinaryOp::Plus
            } else {
                bn_ir::BinaryOp::Minus
            },
            left: old,
            right: one,
            ty: ty.clone(),
            span,
        });
        self.assign_place(place, new, &ty, span)?;
        Ok(if prefix { new } else { old })
    }

    pub(super) fn short_circuit(
        &mut self,
        destination: ValueId,
        operator: &str,
        left: &Expression,
        right: &Expression,
        span: Span,
    ) -> Result<ValueId, Diagnostic> {
        let owned_before = self.owned.len();
        let left = self.expression(left)?;
        let right_block = self.block();
        let short_block = self.block();
        let join = self.block();
        let (then_block, else_block, short_value) = if operator == "AND" {
            (right_block, short_block, false)
        } else {
            (short_block, right_block, true)
        };
        self.terminate_releasing_since(
            Terminator::Branch {
                condition: left,
                then_block,
                else_block,
            },
            owned_before,
        );
        self.current = short_block;
        let short_result = self.value();
        self.emit(Instruction::Constant {
            destination: short_result,
            value: Constant::Boolean(short_value),
            ty: Type::Boolean,
            span,
        });
        self.terminate_releasing_since(Terminator::Jump { target: join }, owned_before);
        self.current = right_block;
        let right = self.expression(right)?;
        let right_result = self.value();
        self.emit(Instruction::Copy {
            destination: right_result,
            source: right,
            ty: Type::Boolean,
            span,
        });
        self.release_owned_since(owned_before);
        let right_end = self.current;
        self.terminate_releasing_since(Terminator::Jump { target: join }, owned_before);
        self.current = join;
        self.emit(Instruction::Phi {
            destination,
            incoming: vec![(short_block, short_result), (right_end, right_result)],
            ty: Type::Boolean,
            span,
        });
        Ok(destination)
    }

    pub(super) fn type_test(&mut self, expression: &Expression) -> Result<ValueId, Diagnostic> {
        let value = match &expression.kind {
            ExpressionKind::TypeTest { type_ref, .. } => {
                let written = type_ref
                    .alternatives
                    .first()
                    .map(type_test_name)
                    .ok_or_else(|| ir_error("invalid IS type test", expression.span))?;
                // HOST types are tested under the canonical name semantic
                // analysis resolved (`HOST.Net.Address` for `N.Address`,
                // `FS.File` for `Disk.File`).
                match self.model.expression(expression.id) {
                    Some(resolved)
                        if resolved.type_name.starts_with("HOST.")
                            || resolved.type_name == "FS.File" =>
                    {
                        resolved.type_name.clone()
                    }
                    // An imported type is tested by identity, whatever the import
                    // alias: `#<module>.<Name>`, which its objects, its handles
                    // and the class model carry. A type of the program may have
                    // the same name.
                    Some(resolved) if let Type::ImportedNamed { module, name } = &resolved.ty => {
                        format!("{}{}.{name}", bn_ir::names::MODULE_PREFIX, module.0)
                    }
                    // `POINTER TO Log.Logger` is a pointer whose element is
                    // the imported type. The test keeps `POINTER TO` and uses
                    // that element's emitted name, not the import alias.
                    Some(resolved)
                        if let Type::Pointer { element, .. } = &resolved.ty
                            && let Type::ImportedNamed { module, name } = element.as_ref() =>
                    {
                        let identity = if self.model.standard_modules.contains(module) {
                            name.clone()
                        } else {
                            format!("#{}.{name}", module.0)
                        };
                        pointer_test_with_identity(&written, &identity)
                    }
                    _ => written,
                }
            }
            ExpressionKind::Name { name } | ExpressionKind::Literal(Literal::TypeName(name)) => {
                name.clone()
            }
            ExpressionKind::Literal(Literal::Null) => {
                bn_types::test_word::TestWord::Null.spelling().into()
            }
            ExpressionKind::Literal(Literal::NotAvailable) => {
                bn_types::test_word::TestWord::NotAvailable
                    .spelling()
                    .into()
            }
            ExpressionKind::Literal(Literal::EndOfFile) => {
                bn_types::test_word::TestWord::EndOfFile.spelling().into()
            }
            ExpressionKind::Literal(Literal::Special(value)) => value.clone(),
            ExpressionKind::Unary { operator, operand } if operator == "Minus" => {
                let ExpressionKind::Literal(Literal::Special(value)) = &operand.kind else {
                    return Err(ir_error("invalid IS test", expression.span));
                };
                format!("-{value}")
            }
            _ => return Err(ir_error("invalid IS test", expression.span)),
        };
        let destination = self.value();
        self.emit(Instruction::Constant {
            destination,
            value: Constant::Type(value.clone()),
            ty: Type::TypeName(value.clone()),
            span: expression.span,
        });
        Ok(destination)
    }
}
