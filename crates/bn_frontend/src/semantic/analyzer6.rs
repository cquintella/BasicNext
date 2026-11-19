#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
    pub(crate) fn record_expression(&mut self, span: Span, ty: &Type, symbol_id: Option<SymbolId>) {
        let resolved = ResolvedExpression {
            span,
            type_name: display(ty),
            ty: ty.clone(),
            symbol_id,
            member_target: None,
        };
        if let Some(existing) = self.resolved_mut(span) {
            *existing = resolved;
        } else {
            self.expression_index.insert(span, self.expressions.len());
            self.expressions.push(resolved);
        }
    }

    /// Records the resolved return type at its reference, where lowering reads
    /// it: `Pets.Animal` names an imported class, not a local one.
    pub(crate) fn record_return_type(
        &mut self,
        signature: Option<&FunctionSignature>,
        ty: Option<&Type>,
    ) {
        if let (Some(signature), Some(ty)) = (signature, ty)
            && !signature.return_type.alternatives.is_empty()
        {
            self.record_expression(signature.return_type.span, ty, None);
        }
    }

    #[allow(clippy::too_many_lines)] // Member lookup enumerates every accepted owner type.
    #[allow(clippy::too_many_lines)] // Member lookup enumerates every accepted owner type.
    pub(crate) fn member_type(
        &self,
        object: &Type,
        name: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        if object == &Type::Unknown {
            return Err(error(
                DiagId::UNRESOLVED_TYPE,
                "member receiver has no resolved type",
                span,
            ));
        }
        if let Type::Module(module) = object {
            return self
                .module_exports
                .get(module)
                .and_then(|exports| exports.get(name))
                .cloned()
                .ok_or_else(|| name_not_found(name, "the exports of the imported module", span));
        }
        if let Type::ImportedNamed {
            module,
            name: imported_name,
        }
        | Type::ImportedTypeName {
            module,
            name: imported_name,
        } = object
        {
            let static_access = matches!(object, Type::ImportedTypeName { .. });
            let member = self
                .imported_types
                .get(&(*module, imported_name.clone()))
                .and_then(|info| info.members.get(name));
            let member = member.ok_or_else(|| {
                name_not_found(
                    name,
                    format!(
                        "the exported members of imported type '{}'",
                        display(object)
                    ),
                    span,
                )
            })?;
            if member.is_static != static_access {
                return Err(type_mismatch(
                    if static_access {
                        "STATIC member"
                    } else {
                        "instance member"
                    },
                    if static_access {
                        "instance access"
                    } else {
                        "type-name access"
                    },
                    "imported member access",
                    span,
                ));
            }
            if member.visibility == MemberVisibility::Protected {
                let owner = format!("#{}.{imported_name}", module.0);
                if !self.within_hierarchy_of(&owner) {
                    return Err(error(
                        DiagId::PROTECTED_ACCESS,
                        format!(
                            "member '{}.{name}' is PROTECTED: accessible only from the body of the declaring class or of a class that EXTENDS it",
                            display(object)
                        ),
                        span,
                    ));
                }
            }
            return Ok(member.ty.clone());
        }
        let (owner, static_access) = match object {
            Type::HostClock => ("HOST.Clock", false),
            Type::HostRandom => ("HOST.Random", false),
            Type::HostConsole => ("HOST.Console", false),
            Type::HostFileSystem => ("HOST.FileSystem", false),
            Type::HostNet => ("HOST.Net", false),
            Type::HostExec => ("HOST.Exec", false),
            Type::HostEnv => ("HOST.Env", false),
            Type::Named(owner) => (owner.as_str(), false),
            Type::TypeName(owner) => (owner.as_str(), true),
            // An alternative is not narrowed here: `b.n` with `b AS Box OR NULL`
            // is a static mismatch even when every arm has `n` (0.6.md, "`IS` narrowing").
            Type::Alternative(_) => {
                return Err(type_mismatch(
                    bn_catalog::text("frontend", "msg.narrowed_value"),
                    display(object),
                    format!("member '{name}'"),
                    span,
                ));
            }
            _ => {
                return Err(type_mismatch(
                    "type with requested member",
                    format!("{} without '{name}'", display(object)),
                    "member access",
                    span,
                ));
            }
        };
        let member = self
            .members
            .get(owner)
            .and_then(|members| members.get(name))
            .ok_or_else(|| name_not_found(name, format!("the members of type '{owner}'"), span))?;
        if member.is_static != static_access {
            return Err(type_mismatch(
                if static_access {
                    "STATIC member"
                } else {
                    "instance member"
                },
                if static_access {
                    "instance access"
                } else {
                    "type-name access"
                },
                format!("member '{owner}.{name}' access"),
                span,
            ));
        }
        if member.visibility == MemberVisibility::Private
            && self.current_class.as_deref() != Some(owner)
        {
            return Err(error(
                DiagId::PRIVATE_ACCESS,
                format!("member '{owner}.{name}' is PRIVATE"),
                span,
            ));
        }
        if member.visibility == MemberVisibility::Protected && !self.within_hierarchy_of(owner) {
            return Err(error(
                DiagId::PROTECTED_ACCESS,
                format!(
                    "member '{owner}.{name}' is PROTECTED: accessible only from the body of the declaring class or of a class that EXTENDS it"
                ),
                span,
            ));
        }
        Ok(member.ty.clone())
    }
    pub(crate) fn validate_is_test(
        &mut self,
        subject: &Type,
        test: &Expression,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let test_type = is_test_type(test).ok_or_else(|| {
            error(
                DiagId::INVALID_ALTERNATIVE_USE,
                "IS requires a type, NULL, NA, EOF, NAN, or INF test",
                test.span,
            )
        })?;
        let test_type = self.resolve_type(test_type);
        // Lowering reads the resolved test type, so an alias-qualified HOST
        // type (`Net.Address`, `N.Address`) reaches the IR under its canonical
        // name (`HOST.Net.Address`), the name runtime values carry.
        self.record_expression(test.span, &test_type, None);
        if is_float(&test_type)
            && matches!(&test.kind, ExpressionKind::Literal(Literal::Special(_)))
            && is_float(subject)
        {
            return Ok(());
        }
        if compatible(subject, &test_type) {
            Ok(())
        } else {
            Err(error(
                DiagId::INVALID_ALTERNATIVE_USE,
                format!(
                    "{} is not an alternative of {}",
                    display(&test_type),
                    display(subject)
                ),
                span,
            ))
        }
    }
    pub(crate) fn narrowed_locals(
        &self,
        condition: &Expression,
        locals: &HashMap<String, Symbol>,
        truth: bool,
    ) -> Result<HashMap<String, Symbol>, Diagnostic> {
        if let ExpressionKind::Unary { operator, operand } = &condition.kind
            && operator == "NOT"
        {
            return self.narrowed_locals(operand, locals, !truth);
        }
        let ExpressionKind::Binary {
            operator,
            left,
            right,
        } = &condition.kind
        else {
            return Ok(locals.clone());
        };
        if operator == "AND" {
            if !truth {
                return Ok(locals.clone());
            }
            let left_locals = self.narrowed_locals(left, locals, true)?;
            return self.narrowed_locals(right, &left_locals, true);
        }
        if operator == "OR" {
            if truth {
                return Ok(locals.clone());
            }
            let left_locals = self.narrowed_locals(left, locals, false)?;
            return self.narrowed_locals(right, &left_locals, false);
        }
        if !matches!(operator.as_str(), "IS" | "Assign" | "NotEqual") {
            return Ok(locals.clone());
        }
        let ExpressionKind::Name { name } = &left.kind else {
            return Ok(locals.clone());
        };
        let test_type = if operator == "IS" {
            self.resolve_type(is_test_type(right).ok_or_else(|| {
                error(
                    DiagId::INVALID_ALTERNATIVE_USE,
                    "IS requires a valid type test",
                    right.span,
                )
            })?)
        } else {
            let Some(test_type) = is_test_type(right) else {
                return Ok(locals.clone());
            };
            if !matches!(test_type, Type::Null | Type::NotAvailable | Type::EndOfFile) {
                return Ok(locals.clone());
            }
            test_type
        };
        let mut narrowed = locals.clone();
        let symbol = narrowed
            .get_mut(name)
            .ok_or_else(|| name_not_found(name, "this scope", left.span))?;
        let Type::Alternative(alternatives) = &symbol.ty else {
            return Ok(narrowed);
        };
        let truth = if operator == "NotEqual" {
            !truth
        } else {
            truth
        };
        let choices: Vec<Type> = if truth {
            alternatives
                .iter()
                .filter(|alternative| compatible(alternative, &test_type))
                .cloned()
                .collect()
        } else {
            alternatives
                .iter()
                .filter(|alternative| !compatible(alternative, &test_type))
                .cloned()
                .collect()
        };
        symbol.ty = match choices.as_slice() {
            [] => Type::Unknown,
            [ty] => ty.clone(),
            _ => Type::Alternative(choices),
        };
        Ok(narrowed)
    }

    /// An integer constant operand (`2`, `-2`, `2 * 3`) takes the
    /// floating-point type of the other operand when its value fits exactly
    /// (0.6.md, "Numeric operands"; BDFL decision, 2026-10-28), so both
    /// backends see `FLOAT op FLOAT`; lowering emits the constant as that
    /// floating-point value. A constant that does not fit keeps its integer
    /// type.
    pub(crate) fn literal_takes_float_type(
        &mut self,
        operand: &Expression,
        operand_type: &Type,
        other_type: &Type,
    ) {
        let kind = match other_type {
            Type::Float(kind) => *kind,
            Type::FloatLiteral => FloatType::Float64,
            _ => return,
        };
        let Type::IntegerLiteral(value) = operand_type else {
            return;
        };
        if crate::types::literals::integer_literal_as_float(value, kind).is_some() {
            self.record_expression(operand.span, &Type::Float(kind), None);
        }
    }

    /// An assignment ends the narrowing of its target: only an `IS` test
    /// narrows, as Swift's optionals (0.6.md, "`IS` narrowing"; BDFL
    /// decision, 2026-10-26).
    pub(crate) fn end_narrowing_of_target(
        target: &Expression,
        locals: &mut HashMap<String, Symbol>,
    ) {
        if let ExpressionKind::Name { name } = &target.kind {
            Self::end_narrowing_of(name, locals);
        }
    }

    /// Ends the narrowing of every binding in `written` (the writes of a
    /// nested block) that `locals` knows.
    pub(crate) fn end_narrowings(written: &HashSet<String>, locals: &mut HashMap<String, Symbol>) {
        for name in written {
            Self::end_narrowing_of(name, locals);
        }
    }

    fn end_narrowing_of(name: &str, locals: &mut HashMap<String, Symbol>) {
        if let Some(symbol) = locals.get_mut(name) {
            symbol.ty = symbol.declared_ty.clone();
        }
    }

    pub(crate) fn direct_base(&self, span: Span) -> Result<String, Diagnostic> {
        let class = self.current_class.as_deref().ok_or_else(|| {
            error(
                DiagId::INVALID_SUPER,
                "SUPER is valid only in a derived CLASS",
                span,
            )
        })?;
        self.class_model.bases.get(class).cloned().ok_or_else(|| {
            error(
                DiagId::INVALID_SUPER,
                "SUPER is valid only in a derived CLASS",
                span,
            )
        })
    }

    pub(crate) fn super_constructor_call(
        &mut self,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let base = self.direct_base(span)?;
        let parameters = self
            .constructors
            .get(&base)
            .map_or_else(Vec::new, |constructor| constructor.parameters.clone());
        if arguments.len() != parameters.len() {
            return Err(type_mismatch(
                format!("{} argument(s)", parameters.len()),
                format!("{} argument(s)", arguments.len()),
                "SUPER constructor call",
                span,
            ));
        }
        for (argument, parameter) in arguments.iter().zip(parameters) {
            let actual = self.expression_as(argument, &parameter, locals)?;
            if !self.compatible(&parameter, &actual) {
                return Err(value_mismatch(
                    &parameter,
                    &actual,
                    "SUPER constructor parameter",
                    argument.span,
                ));
            }
        }
        Ok(Type::Named("VOID".into()))
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn call(
        &mut self,
        callee: &Expression,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        if let ExpressionKind::Name { name } = &callee.kind
            && name == "TYPEOF"
        {
            if arguments.len() != 1 {
                return Err(type_mismatch(
                    "1 argument",
                    format!("{} arguments", arguments.len()),
                    "TYPEOF",
                    span,
                ));
            }
            self.expression(&arguments[0], locals)?;
            self.settle_integer_constant(
                &arguments[0],
                bn_catalog::text("frontend", "msg.typeof_argument"),
            )?;
            return Ok(Type::String);
        }
        let callee_type = self.expression(callee, locals)?;
        if let ExpressionKind::Member { name, .. } = &callee.kind {
            if name == "ABS" && arguments.len() == 1 {
                let ty = default_literal_type(self.expression(&arguments[0], locals)?);
                if is_numeric(&ty) {
                    return Ok(ty);
                }
            } else if name == "SIGN" && arguments.len() == 1 {
                let ty = default_literal_type(self.expression(&arguments[0], locals)?);
                if is_numeric(&ty) {
                    return Ok(ty);
                }
            } else if matches!(name.as_str(), "MIN" | "MAX") && arguments.len() == 1 {
                let ty = self.expression(&arguments[0], locals)?;
                if matches!(ty, Type::Vector { ref element, .. } if is_numeric(element))
                    || matches!(ty, Type::Pointer { ref element, .. } if is_numeric(element))
                {
                    return Ok(match ty {
                        Type::Vector { element, .. } | Type::Pointer { element, .. } => *element,
                        _ => unreachable!(),
                    });
                }
            } else if matches!(name.as_str(), "MIN" | "MAX") && arguments.len() == 2 {
                let ty0 = default_literal_type(self.expression(&arguments[0], locals)?);
                let ty1 = default_literal_type(self.expression(&arguments[1], locals)?);
                if is_numeric(&ty0) && is_numeric(&ty1) {
                    if is_float(&ty0) || is_float(&ty1) {
                        return Ok(Type::Float(FloatType::Float64));
                    }
                    return Ok(ty0);
                }
            }
        }

        let dispatch_receiver = |class: &str| match &callee.kind {
            ExpressionKind::Member { object, .. } => {
                self.resolved(object.span).is_some_and(|expression| {
                    is_dispatch_class(&expression.ty, &self.standard_modules, class)
                })
            }
            _ => false,
        };
        let on_queue = dispatch_receiver("Queue");
        let on_ticket = dispatch_receiver("Ticket");
        let on_filesystem = match &callee.kind {
            ExpressionKind::Member { object, .. } => self
                .resolved(object.span)
                .is_some_and(|expression| expression.ty == Type::HostFileSystem),
            _ => false,
        };
        if let ExpressionKind::Member { name, .. } = &callee.kind {
            if name == "Async" && on_queue {
                let Some((target, rest)) = arguments.split_first() else {
                    return Err(type_mismatch(
                        "FUNCTION target",
                        "missing target",
                        "Async",
                        span,
                    ));
                };
                if !matches!(target.kind, ExpressionKind::Name { .. }) {
                    return Err(error(
                        DiagId::ASYNC_TARGET,
                        "ASYNC submission requires a named function target",
                        span,
                    ));
                }
                let target_type = self.expression(target, locals)?;
                let Type::Function { parameters, .. } = target_type else {
                    return Err(type_mismatch(
                        "FUNCTION",
                        display(&target_type),
                        "Async target",
                        target.span,
                    ));
                };
                if rest.len() != parameters.len() {
                    return Err(type_mismatch(
                        format!("{} worker argument(s)", parameters.len()),
                        format!("{} argument(s)", rest.len()),
                        bn_catalog::text("frontend", "msg.async_call"),
                        span,
                    ));
                }
                if rest.len() > 8 {
                    return Err(type_mismatch(
                        bn_catalog::text("frontend", "msg.at_most_8_worker_arguments"),
                        format!("{} arguments", rest.len()),
                        bn_catalog::text("frontend", "msg.async_call"),
                        span,
                    ));
                }
                for (argument, parameter) in rest.iter().zip(parameters) {
                    if !is_valid_async_parameter_type(
                        &parameter,
                        &self.standard_modules,
                        self.is_standard_module,
                    ) {
                        return Err(type_mismatch(
                            bn_catalog::text(
                                "frontend",
                                "msg.scalar_string_date_time_or_dispatch_handle_2",
                            ),
                            display(&parameter),
                            bn_catalog::text("frontend", "msg.async_worker_argument"),
                            argument.span,
                        ));
                    }
                    let actual = self.expression_as(argument, &parameter, locals)?;
                    if !self.compatible(&parameter, &actual) {
                        return Err(value_mismatch(
                            &parameter,
                            &actual,
                            bn_catalog::text("frontend", "msg.async_worker_argument"),
                            argument.span,
                        ));
                    }
                }
                let Type::Function { return_type, .. } = callee_type.clone() else {
                    return Err(type_mismatch(
                        "callable Async provider",
                        display(&callee_type),
                        "Async provider",
                        span,
                    ));
                };
                return Ok(*return_type);
            }
            if name == "Wait" && on_ticket {
                if arguments.len() != 1 {
                    return Err(type_mismatch(
                        "1 timeout argument",
                        format!("{} arguments", arguments.len()),
                        "AWAIT",
                        span,
                    ));
                }
                if let Some(timeout) = arguments.first().and_then(constant_integer)
                    && !(1..=60_000).contains(&timeout)
                {
                    return Err(error(
                        DiagId::AWAIT_TIMEOUT,
                        "AWAIT timeout must be between 1 and 60000 milliseconds",
                        arguments[0].span,
                    ));
                }
                self.expression(&arguments[0], locals)?;
                return Ok(Type::Unknown);
            }
        }
        let Type::Function {
            parameters,
            return_type,
        } = callee_type
        else {
            for argument in arguments {
                self.expression(argument, locals)?;
            }
            return Err(error(
                DiagId::NOT_CALLABLE,
                format!("{} is not callable", display(&callee_type)),
                span,
            ));
        };
        if arguments.len() != parameters.len() {
            return Err(type_mismatch(
                format!("{} argument(s)", parameters.len()),
                format!("{} argument(s)", arguments.len()),
                "function call",
                span,
            ));
        }
        for (argument, parameter) in arguments.iter().zip(parameters) {
            let actual = self.expression_as(argument, &parameter, locals)?;
            if !self.compatible(&parameter, &actual) {
                return Err(value_mismatch(
                    &parameter,
                    &actual,
                    "function parameter",
                    argument.span,
                ));
            }
        }
        if let ExpressionKind::Member { name, .. } = &callee.kind
            && name == "Open"
            && on_filesystem
            && let Some(mode) = arguments.get(1).and_then(constant_integer)
            && !matches!(mode, 0..=2)
        {
            return Err(error(
                DiagId::INVALID_FILE_MODE,
                "FS.Open mode must be FS.READ, FS.WRITE, or FS.APPEND",
                arguments[1].span,
            ));
        }
        Ok(*return_type)
    }
}

impl Analyzer {
    /// True when the code being analysed is the body of `owner` or of a class
    /// that (transitively) `EXTENDS` it — the `PROTECTED` access set (0.5.2 O3).
    pub(crate) fn within_hierarchy_of(&self, owner: &str) -> bool {
        let Some(current) = self.current_class.as_deref() else {
            return false;
        };
        let mut class = current;
        loop {
            if class == owner {
                return true;
            }
            match self.class_model.bases.get(class) {
                Some(base) => class = base,
                None => return false,
            }
        }
    }
}

impl Analyzer {
    /// The expression resolved at `span`, found through the span index.
    pub(crate) fn resolved(&self, span: Span) -> Option<&ResolvedExpression> {
        self.expression_index
            .get(&span)
            .and_then(|&index| self.expressions.get(index))
    }

    /// The expression resolved at `span`, to update in place.
    pub(crate) fn resolved_mut(&mut self, span: Span) -> Option<&mut ResolvedExpression> {
        self.expression_index
            .get(&span)
            .and_then(|&index| self.expressions.get_mut(index))
    }
}
