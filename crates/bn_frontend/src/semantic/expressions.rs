//! Expression typing: the part of an expression that is not an entry point of `ExpressionTyping`.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

impl ExpressionTyping for Analyzer {
    fn expression_as(
        &mut self,
        expression: &Expression,
        expected: &Type,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        if float32_destination(expected) {
            check_float_literal(
                expression,
                FloatType::Float32,
                bn_catalog::text("frontend", "msg.float32_value"),
            )?;
        }
        if let ExpressionKind::Vector { values } = &expression.kind
            && let Some(fields) = self.struct_field_list(expected)
        {
            return self.struct_literal_as(expression, values, expected, &fields, locals);
        }
        if matches!(&expression.kind, ExpressionKind::Vector { values } if values.is_empty())
            && let Type::Vector {
                element,
                dimensions,
            } = expected
        {
            // The literal has no row, and so no length of its own below: the
            // declared ones hold, but for those left to run time.
            let dimensions = dimensions
                .iter()
                .enumerate()
                .map(|(level, dimension)| match *dimension {
                    _ if level == 0 => 0,
                    bn_types::RUNTIME_DIMENSION => 0,
                    length => length,
                })
                .collect();
            let literal = Type::Vector {
                element: element.clone(),
                dimensions,
            };
            self.record_expression(expression.id, expression.span, &literal, None);
            return Ok(literal);
        }
        if let (
            ExpressionKind::Vector { .. },
            Type::Vector {
                element,
                dimensions,
            },
        ) = (&expression.kind, expected)
            && let Some(shape) = self.declared_vector_shape(expression, element, dimensions.len())
            && shape.len() == dimensions.len()
        {
            return self.vector_literal_as(expression, element, &shape, locals);
        }
        let actual = self.expression(expression, locals)?;
        // An opaque task handle leaves the result type to the surrounding
        // context. Record it before lowering so a call operand is typed just
        // as a binding initializer is.
        if actual == Type::Unknown && self.awaits_task(expression) {
            return self.await_as(expression, expected);
        }
        Ok(actual)
    }

    fn expression(
        &mut self,
        expression: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        crate::stack::guarded(|| self.unbounded_expression(expression, locals))
    }
}

/// The handle of an `AWAIT`, or of the `Wait` of a core `Task`: that call is
/// an `AWAIT`, and any other `Wait` is an ordinary method.
fn awaited_handle(expression: &Expression) -> Option<&Expression> {
    match &expression.kind {
        ExpressionKind::Await { handle, .. } => Some(handle),
        ExpressionKind::Call { callee, .. } => match &callee.kind {
            ExpressionKind::Member { object, name } if name == "Wait" => Some(object),
            _ => None,
        },
        _ => None,
    }
}

impl Analyzer {
    /// Whether `expression`, already typed, waits for the result of a task.
    fn awaits_task(&self, expression: &Expression) -> bool {
        awaited_handle(expression)
            .and_then(|handle| self.recorded_type(handle.id))
            .is_some_and(|receiver| {
                is_core_task_type(&receiver)
                    || is_dispatch_class(&receiver, &self.standard_modules, "Ticket")
            })
    }

    /// Gives the `AWAIT` `expression` the type `expected`, a `T OR Error`.
    fn await_as(&mut self, expression: &Expression, expected: &Type) -> Result<Type, Diagnostic> {
        let has_error = matches!(expected, Type::Alternative(arms) if arms.len() == 2
            && arms.iter().any(|arm| matches!(arm, Type::Named(name) if name == "Error")));
        if !has_error || !expected.is_task_result() {
            return Err(type_mismatch(
                display(expected),
                bn_catalog::text("frontend", "msg.await_result"),
                "AWAIT",
                expression.span,
            ));
        }
        self.record_expression(expression.id, expression.span, expected, None);
        Ok(expected.clone())
    }

    /// The type of a value that goes to no declared type: an `AWAIT` there has
    /// to name its own with `AS`.
    pub(super) fn untargeted_expression(
        &mut self,
        expression: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let actual = self.expression(expression, locals)?;
        if actual == Type::Unknown && self.awaits_task(expression) {
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.await_type_wanted"),
                bn_catalog::text("frontend", "msg.await_without_type"),
                "AWAIT",
                expression.span,
            ));
        }
        Ok(actual)
    }

    #[allow(clippy::too_many_lines)] // Expression alternatives mirror the syntax AST.
    fn unbounded_expression(
        &mut self,
        expression: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let result = match &expression.kind {
            ExpressionKind::Super => Err(error(
                DiagId::INVALID_SUPER,
                "SUPER is only valid as SUPER(...) or SUPER.Name(...)",
                expression.span,
            )),
            ExpressionKind::Literal(Literal::TypeName(name)) => Err(error(
                DiagId::TYPE_NAME_AS_VALUE,
                format!("type name '{name}' is not a first-class value"),
                expression.span,
            )),
            ExpressionKind::TypeTest { .. } => Err(error(
                DiagId::TYPE_NAME_AS_VALUE,
                "a type test may appear only to the right of IS",
                expression.span,
            )),
            ExpressionKind::Literal(literal) => {
                check_float_literal(
                    expression,
                    FloatType::Float64,
                    bn_catalog::text("frontend", "msg.floating_point_literal"),
                )?;
                Ok(literal_type(literal))
            }
            ExpressionKind::Input { prompt } => {
                if let Some(prompt) = prompt {
                    let prompt_type = self.expression(prompt, locals)?;
                    if prompt_type != Type::String {
                        return Err(error(
                            DiagId::INPUT_PROMPT_TYPE,
                            "INPUT prompt must be STRING",
                            prompt.span,
                        ));
                    }
                }
                Ok(Type::Alternative(vec![Type::String, Type::EndOfFile]))
            }
            ExpressionKind::HostCapability { name } if name == "Args" => {
                self.require_start(expression.span)?;
                Err(error(
                    DiagId::INVALID_HOST_ARGS_USE,
                    "HOST.Args is valid only in LEN(HOST.Args) or HOST.Args[index]",
                    expression.span,
                ))
            }
            // Every capability is reached with or without an IMPORT
            // (0.7.md, "Host capabilities").
            ExpressionKind::HostCapability { name } => host_capability_type(name, expression.span),
            ExpressionKind::Length { operand } => {
                if matches!(operand.kind, ExpressionKind::HostCapability { ref name } if name == "Args")
                {
                    self.require_start(operand.span)?;
                    Ok(Type::Integer(IntegerType::Int32))
                } else {
                    let ty = self.expression(operand, locals)?;
                    length_type(&ty, operand.span)
                }
            }
            ExpressionKind::SizeOf { operand } => {
                let ty = self.expression(operand, locals)?;
                self.sizeof_type(&ty, operand.span)
            }
            ExpressionKind::Name { name } if name == bn_ir::names::REQUIRE_LIVE => {
                Err(type_mismatch(
                    bn_catalog::text("frontend", "msg.require_live_direct"),
                    display(&bn_ir::names::require_live_signature()),
                    name,
                    expression.span,
                ))
            }
            ExpressionKind::Name { name } => self
                .lookup(name, locals)
                .map(|symbol| symbol.ty.clone())
                .ok_or_else(|| undefined_name(name, "expression lookup", expression.span)),
            ExpressionKind::Vector { values } => {
                if vector_shape(expression).is_none() {
                    return Err(type_mismatch(
                        "rectangular vector",
                        "inconsistent dimensions",
                        "vector literal",
                        expression.span,
                    ));
                }
                let mut element_type = Type::Unknown;
                for value in values {
                    let actual = self.expression(value, locals)?;
                    // The rule of 0.7.md, "Vector literals take a declared
                    // destination": a scalar element is checked against the
                    // first element's type by the assignment rules; rows keep
                    // their own check.
                    let rows = matches!(element_type, Type::Vector { .. });
                    let expected = if rows {
                        element_type.clone()
                    } else {
                        default_literal_type(element_type.clone())
                    };
                    let fits = if rows {
                        comparable(&expected, &actual)
                    } else {
                        self.compatible(&expected, &actual)
                    };
                    if element_type == Type::Unknown {
                        element_type = actual;
                    } else if !fits {
                        return Err(value_mismatch(
                            &expected,
                            &actual,
                            VECTOR_LITERAL_ELEMENT,
                            value.span,
                        ));
                    }
                }
                if matches!(element_type, Type::IntegerLiteral(_)) {
                    for value in values {
                        self.settle_integer_constant(value, VECTOR_LITERAL_ELEMENT)?;
                    }
                }
                if element_type == Type::Unknown {
                    return Err(type_mismatch(
                        "inferable element type",
                        "empty vector",
                        "vector literal",
                        expression.span,
                    ));
                }
                let element_type = match element_type {
                    Type::Vector { element, .. } => *element,
                    element => element,
                };
                Ok(Type::Vector {
                    element: Box::new(default_literal_type(element_type)),
                    dimensions: vector_shape(expression)
                        .expect("validated vector shape")
                        .into_iter()
                        .map(|dimension| u64::try_from(dimension).expect("usize fits u64"))
                        .collect(),
                })
            }
            ExpressionKind::New {
                type_name,
                arguments,
            } => {
                let allocation_type = self.resolve_type(type_from_name(type_name));
                let mut argument_types = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    let argument_type = self.expression(argument, locals)?;
                    if matches!(allocation_type, Type::Integer(_) | Type::Float(_))
                        && !is_integer(&argument_type)
                    {
                        return Err(error(
                            DiagId::ALLOCATION_SIZE_INVALID,
                            "numeric NEW length must be integral",
                            argument.span,
                        ));
                    }
                    if matches!(allocation_type, Type::Integer(_) | Type::Float(_))
                        && constant_integer(argument).is_some_and(|length| length < 0)
                    {
                        return Err(error(
                            DiagId::ALLOCATION_SIZE_INVALID,
                            bn_catalog::text("memory", "allocation.negative"),
                            argument.span,
                        ));
                    }
                    argument_types.push(argument_type);
                }
                Ok(match allocation_type {
                    Type::Integer(kind) => Type::Pointer {
                        element: Box::new(Type::Integer(kind)),
                        length: allocation_length(arguments),
                    },
                    Type::Float(kind) => Type::Pointer {
                        element: Box::new(Type::Float(kind)),
                        length: allocation_length(arguments),
                    },
                    Type::ImportedNamed { module, name } => {
                        let info = self
                            .imported_types
                            .get(&(module, name.clone()))
                            .ok_or_else(|| {
                                error(
                                    DiagId::UNKNOWN_TYPE,
                                    format!("imported type '{type_name}' is unavailable"),
                                    expression.span,
                                )
                            })?;
                        if info.kind != DeclarationKind::Class {
                            return Err(error(
                                DiagId::INVALID_CONSTRUCTOR,
                                format!("NEW requires a CLASS, found '{type_name}'"),
                                expression.span,
                            ));
                        }
                        let constructor = info.constructor.as_ref().ok_or_else(|| {
                            error(
                                DiagId::PRIVATE_ACCESS,
                                format!(
                                    "CLASS '{type_name}' has only an implicit PRIVATE constructor"
                                ),
                                expression.span,
                            )
                        })?;
                        if !constructor.public {
                            return Err(error(
                                DiagId::PRIVATE_ACCESS,
                                format!("constructor for CLASS '{type_name}' is PRIVATE"),
                                expression.span,
                            ));
                        }
                        if constructor.parameters.len() != argument_types.len()
                            || constructor
                                .parameters
                                .iter()
                                .zip(&argument_types)
                                .any(|(expected, actual)| !self.compatible(expected, actual))
                        {
                            return Err(error(
                                DiagId::INVALID_CONSTRUCTOR,
                                format!("arguments do not match constructor for '{type_name}'"),
                                expression.span,
                            ));
                        }
                        Type::ImportedNamed { module, name }
                    }
                    Type::Named(name) if name == "Error" => {
                        if let (Some(Type::IntegerLiteral(raw)), Some(argument)) =
                            (argument_types.get(1), arguments.get(1))
                            && integer_literal_fits(raw, IntegerType::Int32)
                        {
                            let code_type = Type::Integer(IntegerType::Int32);
                            self.record_expression(argument.id, argument.span, &code_type, None);
                            argument_types[1] = code_type;
                        }
                        if argument_types != bn_types::error_codes::CONSTRUCTOR_PARAMETERS {
                            return Err(error(
                                DiagId::INVALID_CONSTRUCTOR,
                                bn_catalog::text("frontend", "msg.error_signature"),
                                expression.span,
                            ));
                        }
                        Type::Named(name)
                    }
                    Type::Named(name) if name == "FS.File" => Type::Named(name),
                    _ => {
                        if self.declaration_kinds.get(type_name) != Some(&DeclarationKind::Class) {
                            return Err(error(
                                DiagId::INVALID_CONSTRUCTOR,
                                format!("NEW requires a declared CLASS, found '{type_name}'"),
                                expression.span,
                            ));
                        }
                        let constructor = self.constructors.get(type_name).cloned().or_else(|| {
                            (self.current_class.as_deref() == Some(type_name.as_str())
                                && arguments.is_empty())
                            .then_some(Constructor {
                                parameters: Vec::new(),
                                public: false,
                            })
                        });
                        let Some(constructor) = constructor else {
                            return Err(error(
                                DiagId::PRIVATE_ACCESS,
                                format!(
                                    "CLASS '{type_name}' has only an implicit PRIVATE constructor"
                                ),
                                expression.span,
                            ));
                        };
                        if !constructor.public
                            && self.current_class.as_deref() != Some(type_name.as_str())
                        {
                            return Err(error(
                                DiagId::PRIVATE_ACCESS,
                                format!("constructor for CLASS '{type_name}' is PRIVATE"),
                                expression.span,
                            ));
                        }
                        if constructor.parameters.len() != argument_types.len() {
                            return Err(error(
                                DiagId::INVALID_CONSTRUCTOR,
                                format!(
                                    "constructor for CLASS '{type_name}' expects {} argument(s), found {}",
                                    constructor.parameters.len(),
                                    argument_types.len()
                                ),
                                expression.span,
                            ));
                        }
                        for ((expected, actual), argument) in constructor
                            .parameters
                            .iter()
                            .zip(&argument_types)
                            .zip(arguments)
                        {
                            if !self.compatible(expected, actual) {
                                return Err(error(
                                    DiagId::INVALID_CONSTRUCTOR,
                                    format!(
                                        "constructor argument has type {}, expected {}",
                                        display(actual),
                                        display(expected)
                                    ),
                                    argument.span,
                                ));
                            }
                        }
                        Type::Named(type_name.clone())
                    }
                })
            }
            ExpressionKind::Unary { operator, operand } => {
                let operand_type = self.expression(operand, locals)?;
                match operator.as_str() {
                    "Minus" if is_numeric(&operand_type) => {
                        // The operand's type carries its constant value.
                        if let Type::IntegerLiteral(text) = &operand_type
                            && let Some(value) = parse_integer(text).and_then(i128::checked_neg)
                        {
                            Ok(Type::IntegerLiteral(value.to_string()))
                        } else if operand_type == Type::FloatLiteral
                            && float_literal_leaf(expression).is_some()
                        {
                            // A negated float literal is a literal: it takes the
                            // type of the operand beside it (0.7.md, "Floating-point
                            // literals out of range").
                            Ok(Type::FloatLiteral)
                        } else {
                            Ok(default_literal_type(operand_type))
                        }
                    }
                    "NOT" if operand_type == Type::Boolean => Ok(Type::Boolean),
                    "NOT" if is_integer(&operand_type) => self.settle_integer_constant(
                        operand,
                        &bn_catalog::fill("frontend", "msg.operand_of", &[("operator", &"NOT")]),
                    ),
                    _ => Err(type_mismatch(
                        "operand accepted by operator",
                        display(&operand_type),
                        format!("unary operator {operator}"),
                        expression.span,
                    )),
                }
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                if operator == "AND" || operator == "OR" {
                    self.mark_usable(left, operator == "AND");
                }
                let left_type = self.expression(left, locals)?;
                if operator == "IS" {
                    self.validate_is_test(&left_type, right, expression.span)?;
                    self.declare_tested_name(&left_type, right, locals)?;
                    Ok(Type::Boolean)
                } else if (operator == "AND" || operator == "OR") && left_type == Type::Boolean {
                    // The right operand sees a narrowed binding (0.7.md, "`IS` narrowing").
                    let narrowed = self.narrowed_locals(left, locals, operator == "AND")?;
                    let right_type = self.expression(right, &narrowed)?;
                    if right_type != Type::Boolean {
                        return Err(type_mismatch(
                            "BOOLEAN",
                            display(&right_type),
                            bn_catalog::fill(
                                "frontend",
                                "msg.binary_operator",
                                &[("operator", &operator)],
                            ),
                            right.span,
                        ));
                    }
                    Ok(Type::Boolean)
                } else {
                    let right_type = self.expression(right, locals)?;
                    let (left_type, right_type) =
                        self.settle_undestined_operands(expression, left_type, right_type)?;
                    let result = binary_type(operator, &left_type, &right_type, expression)?;
                    let context = bn_catalog::fill(
                        "frontend",
                        "msg.binary_operator",
                        &[("operator", &operator)],
                    );
                    float32_operand_literal(left, &left_type, &right_type, &context)?;
                    float32_operand_literal(right, &right_type, &left_type, &context)?;
                    self.literal_takes_float_type(left, &left_type, &right_type);
                    self.literal_takes_float_type(right, &right_type, &left_type);
                    Ok(result)
                }
            }
            ExpressionKind::Call { callee, arguments } => {
                if matches!(callee.kind, ExpressionKind::Super) {
                    self.super_constructor_call(arguments, locals, expression.span)
                } else {
                    self.call(callee, arguments, locals, expression.span)
                }
            }
            ExpressionKind::AsyncCoreSubmit { target, arguments } => {
                self.core_async_submit(target, arguments, locals, expression.span)
            }
            ExpressionKind::Await { handle, timeout } => {
                let handle_type = self.expression(handle, locals)?;
                if !is_core_task_type(&handle_type) {
                    // An alternative holds no ticket yet: the member lookup
                    // refuses it as it does for every other member.
                    self.member_type_callable(&handle_type, "Wait", handle.span)?;
                    if !is_dispatch_class(&handle_type, &self.standard_modules, "Ticket") {
                        return Err(type_mismatch(
                            bn_catalog::text("frontend", "msg.await_expected_handle"),
                            display(&handle_type),
                            "AWAIT",
                            handle.span,
                        ));
                    }
                }
                self.validate_await_timeout(timeout, locals)
            }
            ExpressionKind::Member { object, name }
                if matches!(object.kind, ExpressionKind::Super) =>
            {
                let base = self.direct_base(expression.span)?;
                self.member_type_value(&Type::Named(base), name, expression.span)
            }
            ExpressionKind::Member { object, name } => {
                let object_type = self.expression(object, locals)?;
                self.member_type_value(&object_type, name, expression.span)
            }
            ExpressionKind::Index { object, index } => {
                let object_type = if matches!(object.kind, ExpressionKind::HostCapability { ref name } if name == "Args")
                {
                    self.require_start(object.span)?;
                    Type::HostArgs
                } else {
                    self.expression(object, locals)?
                };
                let index_type = self.expression(index, locals)?;
                if !is_integer(&index_type) {
                    return Err(type_mismatch(
                        "INTEGER",
                        display(&index_type),
                        "index expression",
                        index.span,
                    ));
                }
                match object_type {
                    Type::Vector {
                        element,
                        mut dimensions,
                    } => {
                        if dimensions.len() <= 1 {
                            Ok(*element)
                        } else {
                            dimensions.remove(0);
                            Ok(Type::Vector {
                                element,
                                dimensions,
                            })
                        }
                    }
                    Type::Pointer { element, .. } if !is_void(&element) => Ok(*element),
                    Type::Pointer { .. } => Err(type_mismatch(
                        "typed pointer",
                        "POINTER TO VOID",
                        "pointer indexing",
                        object.span,
                    )),
                    Type::String | Type::HostArgs => Ok(Type::String),
                    // Only `POINTER TO T OR NULL` indexes before a test: the
                    // null region is a run-time stop. Any other alternative
                    // may hold a value that is no region, or a region of
                    // another element, so `IS` narrows it first.
                    Type::Alternative(types) => {
                        nullable_region_element(&types).cloned().ok_or_else(|| {
                            type_mismatch(
                                "indexable alternative",
                                display(&Type::Alternative(types)),
                                "index operation",
                                object.span,
                            )
                        })
                    }
                    Type::Unknown => Err(error(
                        DiagId::UNRESOLVED_TYPE,
                        "indexed expression has no resolved type",
                        object.span,
                    )),
                    other => Err(type_mismatch(
                        "indexable value",
                        display(&other),
                        "index operation",
                        object.span,
                    )),
                }
            }
            ExpressionKind::Increment { target, delta, .. } => {
                // 0.6.1 S1': typed exactly as `target += 1` / `-= 1`; the
                // expression has the target's type (prefix: new value,
                // postfix: old value — a lowering concern).
                // Same target rules as a compound assignment. `assignment_target`
                // takes `&mut`, and this expression only reads `locals`, so it
                // checks a scratch copy.
                let mut scratch = locals.clone();
                let target_type = self.assignment_target(target, &mut scratch)?;
                if numeric_result(&target_type, &target_type).is_none() {
                    return Err(type_mismatch(
                        "numeric assignment target",
                        display(&target_type),
                        if *delta > 0 { "++" } else { "--" },
                        expression.span,
                    ));
                }
                Ok(target_type)
            }
            ExpressionKind::Cast { type_ref, value } => {
                let source = self.expression(value, locals)?;
                let target = self.resolve_reference(type_ref);
                if source == Type::Unknown && self.awaits_task(value) {
                    let awaited = Type::Alternative(vec![target, Type::Named("Error".into())]);
                    let awaited = self.await_as(value, &awaited)?;
                    self.record_expression(expression.id, expression.span, &awaited, None);
                    return Ok(awaited);
                }
                if !conversion_allowed(&source, &target) {
                    // C3: name what AS STRING accepts, not its target.
                    let expected = if target == Type::String {
                        "number or BOOLEAN".to_string()
                    } else {
                        display(&target)
                    };
                    return Err(type_mismatch(
                        expected,
                        display(&source),
                        "type conversion",
                        expression.span,
                    ));
                }
                Ok(target)
            }
        };
        let ty = result?;
        let symbol_id = match &expression.kind {
            ExpressionKind::Name { name } => self.lookup(name, locals).map(|symbol| symbol.id),
            _ => None,
        };
        self.record_expression(expression.id, expression.span, &ty, symbol_id);
        if let ExpressionKind::Member { object, name } = &expression.kind {
            self.record_member_target(expression, object, name);
        }
        if matches!(expression.kind, ExpressionKind::New { .. })
            && let Some(target) = constructor_target(&ty)
            && let Some(resolved) = self.resolved_mut(expression.id)
        {
            resolved.member_target = Some(target);
        }
        if let ExpressionKind::Call { callee, .. } = &expression.kind
            && matches!(callee.kind, ExpressionKind::Super)
            && let Ok(base) = self.direct_base(expression.span)
            && let Some(resolved) = self.resolved_mut(expression.id)
        {
            resolved.member_target = Some(MemberTarget {
                module: None,
                owner: Some(base),
                name: "CONSTRUCTOR".into(),
            });
        }
        Ok(ty)
    }

    pub(crate) fn call_target_expression(
        &mut self,
        expression: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        let ExpressionKind::Member { object, name } = &expression.kind else {
            return self.expression(expression, locals);
        };
        let ty = if matches!(object.kind, ExpressionKind::Super) {
            let base = self.direct_base(expression.span)?;
            self.member_type_super_method(&base, name, expression.span)?
        } else {
            let object_type = self.expression(object, locals)?;
            self.member_type_callable(&object_type, name, expression.span)?
        };
        self.record_expression(expression.id, expression.span, &ty, None);
        self.record_member_target(expression, object, name);
        Ok(ty)
    }

    fn record_member_target(&mut self, expression: &Expression, object: &Expression, name: &str) {
        if matches!(object.kind, ExpressionKind::Super)
            && let Ok(base) = self.direct_base(expression.span)
        {
            let declaring = self.member_owner(&base, name).unwrap_or(base);
            if let Some(resolved) = self.resolved_mut(expression.id) {
                resolved.member_target = Some(MemberTarget {
                    module: None,
                    owner: Some(declaring),
                    name: name.to_owned(),
                });
            }
        }
        let object_type = self.resolved(object.id).map(|resolved| resolved.ty.clone());
        if let Some(mut target) = object_type.and_then(|ty| member_target(&ty, name)) {
            let resolved_owner = target
                .owner
                .as_deref()
                .filter(|_| target.module.is_none())
                .and_then(|owner| self.member_owner(owner, name));
            if let Some(owner) = resolved_owner {
                target.owner = Some(owner);
            } else if let (Some(module), Some(owner)) = (target.module, target.owner.as_deref())
                && let Some((decl_module, decl_owner)) = self
                    .imported_types
                    .get(&(module, owner.to_owned()))
                    .and_then(|info| info.member_owners.get(name))
            {
                target.module = Some(*decl_module);
                target.owner = Some(decl_owner.clone());
            }
            if let Some(resolved) = self.resolved_mut(expression.id) {
                resolved.member_target = Some(target);
            }
        }
    }
}
