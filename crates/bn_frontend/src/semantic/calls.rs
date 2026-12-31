//! Calls: member and function calls, typed `INT64(...)` calls, `ASYNC` submission, `AWAIT` and `SUPER` construction.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

/// Formats expected parameter counts when a member supports overloads.
fn format_expected_arities(base_arity: usize, overloads: &[Vec<Type>]) -> String {
    if overloads.is_empty() {
        return format!("{base_arity} argument(s)");
    }
    let mut counts = Vec::with_capacity(1 + overloads.len());
    counts.push(base_arity);
    for candidate in overloads {
        if !counts.contains(&candidate.len()) {
            counts.push(candidate.len());
        }
    }
    counts.sort_unstable();
    let list = counts
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" or ");
    format!("{list} argument(s)")
}

/// The type word a typed member names a numeric type by (`INT64`): the
/// canonical spelling, never an alias.
fn typed_member_word(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Integer(kind) => Some(bn_types::integer_type_name(*kind)),
        Type::Float(FloatType::Float32) => Some("FLOAT32"),
        Type::Float(FloatType::Float64) => Some("FLOAT64"),
        _ => None,
    }
}

fn parameter_mismatch(expected: &Type, actual: &Type, span: Span) -> Diagnostic {
    value_mismatch(expected, actual, "function parameter", span)
}

impl Analyzer {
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
        self.record_expression(test.id, test.span, &test_type, None);
        if is_float(&test_type)
            && matches!(&test.kind, ExpressionKind::Literal(Literal::Special(_)))
            && is_float(subject)
        {
            return Ok(());
        }
        if super::narrowing::may_hold(subject, &test_type) {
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

    pub(crate) fn core_async_submit(
        &mut self,
        target: &Expression,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        self.validate_async_submit_args(target, arguments, locals, span)?;
        Ok(Type::Alternative(vec![
            Type::Named("Task".into()),
            Type::Named("Error".into()),
        ]))
    }

    fn validate_async_submit_args(
        &mut self,
        target: &Expression,
        rest: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let target_type = self.expression(target, locals)?;
        let Type::Function {
            parameters,
            return_type,
        } = target_type
        else {
            return Err(type_mismatch(
                "FUNCTION",
                display(&target_type),
                "Async target",
                target.span,
            ));
        };
        // An `ASYNC FUNCTION` was checked where it is declared; any other
        // worker is checked here, by the same rule.
        if !return_type.is_task_result() {
            return Err(error(
                DiagId::ASYNC_RETURN_TYPE,
                bn_catalog::fill(
                    "frontend",
                    "msg.async_result_type",
                    &[("found", &display(&return_type))],
                ),
                target.span,
            ));
        }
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
        Ok(())
    }

    fn validate_await_call(
        &mut self,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let [timeout] = arguments else {
            return Err(type_mismatch(
                "1 timeout argument",
                format!("{} arguments", arguments.len()),
                "AWAIT",
                span,
            ));
        };
        self.validate_await_timeout(timeout, locals)
    }

    /// Checks the timeout of an `AWAIT`, whose result type the context gives.
    pub(crate) fn validate_await_timeout(
        &mut self,
        timeout: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        if let Some(value) = constant_integer(timeout)
            && !(1..=60_000).contains(&value)
        {
            return Err(error(
                DiagId::AWAIT_TIMEOUT,
                "AWAIT timeout must be between 1 and 60000 milliseconds",
                timeout.span,
            ));
        }
        self.expression(timeout, locals)?;
        Ok(Type::Unknown)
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
            && name == bn_ir::names::REQUIRE_LIVE
        {
            if let [argument] = arguments
                && self.expression(argument, locals)? == Type::Boolean
            {
                return Ok(Type::Named("VOID".into()));
            }
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.require_live_expected"),
                bn_catalog::text("frontend", "msg.require_live_actual"),
                name,
                span,
            ));
        }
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
            self.untargeted_expression(&arguments[0], locals)?;
            self.settle_integer_constant(
                &arguments[0],
                bn_catalog::text("frontend", "msg.typeof_argument"),
            )?;
            return Ok(Type::String);
        }
        if let ExpressionKind::Name { name } = &callee.kind
            && name == "STR"
        {
            if arguments.len() != 1 {
                return Err(type_mismatch(
                    "1 argument",
                    format!("{} arguments", arguments.len()),
                    "STR",
                    span,
                ));
            }
            let source = self.expression(&arguments[0], locals)?;
            self.settle_integer_constant(
                &arguments[0],
                bn_catalog::text("frontend", "msg.str_argument"),
            )?;
            if !matches!(
                source,
                Type::Integer(_) | Type::IntegerLiteral(_) | Type::Float(_) | Type::FloatLiteral
            ) {
                return Err(type_mismatch("number", display(&source), "STR", span));
            }
            return Ok(Type::String);
        }
        if let ExpressionKind::Member { object, name } = &callee.kind
            && name == "Wait"
        {
            let receiver_ty = self.expression(object, locals)?;
            if is_core_task_type(&receiver_ty) {
                return self.validate_await_call(arguments, locals, span);
            }
        }
        let callee_type = self.call_target_expression(callee, locals)?;
        if let ExpressionKind::Member { object, name } = &callee.kind
            && let Some(Type::Module(module)) = self.recorded_type(object.id)
            && let Some(result) =
                self.typed_call(module, name, &callee_type, arguments, locals, callee.span)?
        {
            return Ok(result);
        }

        let dispatch_receiver = |class: &str| match &callee.kind {
            ExpressionKind::Member { object, .. } => {
                self.resolved(object.id).is_some_and(|expression| {
                    is_dispatch_class(&expression.ty, &self.standard_modules, class)
                })
            }
            _ => false,
        };
        let on_queue = dispatch_receiver("Queue");
        let on_filesystem = match &callee.kind {
            ExpressionKind::Member { object, .. } => self
                .resolved(object.id)
                .is_some_and(|expression| expression.ty == Type::HostFileSystem),
            _ => false,
        };
        if let ExpressionKind::Member { name, .. } = &callee.kind
            && name == "Async"
            && on_queue
        {
            let Some((target, rest)) = arguments.split_first() else {
                return Err(type_mismatch(
                    "FUNCTION target",
                    "missing target",
                    "Async",
                    span,
                ));
            };
            self.validate_async_submit_args(target, rest, locals, span)?;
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
        let member_overloads = self
            .resolved(callee.id)
            .and_then(|resolved| resolved.member_target.as_ref())
            .and_then(|target| {
                target
                    .owner
                    .as_ref()
                    .map(|owner| (owner.clone(), target.name.clone()))
            })
            .and_then(|key| self.member_overloads.get(&key).cloned())
            .unwrap_or_default();
        let base_arity = parameters.len();
        let mut parameters = parameters;
        if arguments.len() != base_arity
            && let Some(matched) = member_overloads
                .iter()
                .find(|candidate| candidate.len() == arguments.len())
        {
            parameters.clone_from(matched);
            if let Some(existing) = self.resolved_mut(callee.id) {
                let overloaded = Type::Function {
                    parameters: parameters.clone(),
                    return_type: return_type.clone(),
                };
                existing.type_name = display(&overloaded);
                existing.ty = overloaded;
            }
        }
        if arguments.len() != parameters.len() {
            return Err(type_mismatch(
                format_expected_arities(base_arity, &member_overloads),
                format!("{} argument(s)", arguments.len()),
                "function call",
                span,
            ));
        }
        let native = self.calls_native_member(callee);
        for (argument, parameter) in arguments.iter().zip(parameters) {
            let actual = self.expression_as(argument, &parameter, locals)?;
            if !(self.compatible(&parameter, &actual)
                || native && read_as_float(&parameter, &actual))
            {
                return Err(parameter_mismatch(&parameter, &actual, argument.span));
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

    /// Whether `callee` names a library member its native provider serves.
    fn calls_native_member(&self, callee: &Expression) -> bool {
        let Some(target) = self
            .resolved(callee.id)
            .and_then(|resolved| resolved.member_target.as_ref())
        else {
            return false;
        };
        // An inherited member names its class in another module: `#3.DataFrame`.
        let (module, member) = match &target.owner {
            None => (target.module, target.name.clone()),
            Some(owner) => {
                let (module, class) = owner
                    .strip_prefix('#')
                    .and_then(|owner| owner.split_once('.'))
                    .and_then(|(id, class)| Some((Some(ModuleId(id.parse().ok()?)), class)))
                    .unwrap_or((target.module, owner));
                (module, format!("{class}.{}", target.name))
            }
        };
        module
            .and_then(|module| self.native_members.get(&module))
            .is_some_and(|members| members.contains(&member))
    }

    /// A call to a polymorphic form of a library module (`Math.ABS(x)`,
    /// `Math.MIN(a, b)`, `Math.MIN(values)`), served by the typed member its
    /// descriptor declares for the argument types (`ABS_INT64`,
    /// `MIN_INT64`, `MIN_INT64_VECTOR`). Returns the result type and records
    /// the member for lowering; `None` when no typed member serves the call,
    /// which the module's own signature then checks.
    fn typed_call(
        &mut self,
        module: ModuleId,
        name: &str,
        callee_type: &Type,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Option<Type>, Diagnostic> {
        let Some(members) = self.typed_members.get(&module) else {
            return Ok(None);
        };
        let serves_name =
            |member: &String| bn_types::typed_member_public_name(member) == Some(name);
        if !members.keys().any(serves_name) {
            return Ok(None);
        }
        let float_only = members
            .keys()
            .filter(|member| serves_name(member))
            .all(|member| member.ends_with("_FLOAT32") || member.ends_with("_FLOAT64"));
        if float_only {
            return self.float_typed_call(module, name, callee_type, arguments, locals, span);
        }
        let (operand, vector) = match arguments {
            [value] => match self.expression(value, locals)? {
                Type::Vector { element, .. } | Type::Pointer { element, .. }
                    if is_numeric(&element) =>
                {
                    (*element, true)
                }
                ty if is_numeric(&ty)
                    || matches!(ty, Type::IntegerLiteral(_) | Type::FloatLiteral) =>
                {
                    (
                        default_literal_type(self.settle_integer_constant(value, name)?),
                        false,
                    )
                }
                _ => return Ok(None),
            },
            [left, right] => {
                let left_type = self.expression(left, locals)?;
                let right_type = self.expression(right, locals)?;
                let numeric = |ty: &Type| {
                    is_numeric(ty) || matches!(ty, Type::IntegerLiteral(_) | Type::FloatLiteral)
                };
                if !numeric(&left_type) || !numeric(&right_type) {
                    return Ok(None);
                }
                let promoted = match (&left_type, &right_type) {
                    (Type::IntegerLiteral(_), Type::IntegerLiteral(_)) => {
                        let left_type = self.settle_integer_constant(left, name)?;
                        let right_type = self.settle_integer_constant(right, name)?;
                        numeric_result(&left_type, &right_type)
                    }
                    _ => numeric_result(&left_type, &right_type).map(default_literal_type),
                };
                float32_operand_literal(left, &left_type, &right_type, name)?;
                float32_operand_literal(right, &right_type, &left_type, name)?;
                let Some(promoted) = promoted else {
                    return Err(type_mismatch(
                        display(&left_type),
                        display(&right_type),
                        name,
                        span,
                    ));
                };
                (promoted, false)
            }
            _ => return Ok(None),
        };
        let Some(word) = typed_member_word(&operand) else {
            return Ok(None);
        };
        let member = if vector {
            format!("{name}_{word}_VECTOR")
        } else {
            format!("{name}_{word}")
        };
        let served = self
            .typed_members
            .get(&module)
            .and_then(|members| members.get(&member))
            .is_some_and(|parameters| *parameters == arguments.len());
        if !served {
            return Ok(None);
        }
        let operands = vec![(!vector).then(|| operand.clone()); arguments.len()];
        self.typed_calls.insert(
            span,
            TypedCall {
                module,
                member,
                operands,
            },
        );
        Ok(Some(operand))
    }

    /// Floating-only polymorphic library calls (`FLOOR`, `ROUND`, `POW`, `FMA`,
    /// `StudentT`, ...): all-`FLOAT32` calls dispatch to `<Name>_FLOAT32`, mixed
    /// `FLOAT32`/`FLOAT` calls widen to `<Name>`, all-`FLOAT` calls stay on the
    /// public `<Name>` without re-evaluating arguments, and invalid arguments
    /// report `TYPE_MISMATCH` on the offending argument directly.
    fn float_typed_call(
        &mut self,
        module: ModuleId,
        name: &str,
        callee_type: &Type,
        arguments: &[Expression],
        locals: &HashMap<String, Symbol>,
        span: Span,
    ) -> Result<Option<Type>, Diagnostic> {
        let Type::Function {
            parameters,
            return_type,
        } = callee_type
        else {
            return Ok(None);
        };
        if parameters.len() != arguments.len() || **return_type != Type::Float(FloatType::Float64) {
            return Ok(None);
        }
        let f32_member = format!("{name}_FLOAT32");
        let served = self
            .typed_members
            .get(&module)
            .and_then(|members| members.get(&f32_member))
            .is_some_and(|arity| *arity == arguments.len());
        if !served {
            return Ok(None);
        }
        let mut saw_f32 = false;
        let mut saw_f64 = false;
        let mut float_args: Vec<(usize, Type)> = Vec::new();
        for (index, (argument, expected)) in arguments.iter().zip(parameters).enumerate() {
            let actual = self.expression_as(argument, expected, locals)?;
            if *expected == Type::Float(FloatType::Float64) {
                match actual {
                    Type::Float(FloatType::Float32) => saw_f32 = true,
                    Type::Float(FloatType::Float64) => saw_f64 = true,
                    Type::FloatLiteral => {}
                    _ => {
                        return Err(parameter_mismatch(expected, &actual, argument.span));
                    }
                }
                float_args.push((index, actual));
            } else if !self.compatible(expected, &actual) {
                return Err(parameter_mismatch(expected, &actual, argument.span));
            }
        }
        if !saw_f32 {
            // Arguments were already type-checked once against the FLOAT64
            // signature; returning here avoids re-walking nested calls in `call`.
            return Ok(Some(Type::Float(FloatType::Float64)));
        }
        let (target, member) = if saw_f64 {
            (Type::Float(FloatType::Float64), name.to_owned())
        } else {
            for (index, actual) in &float_args {
                float32_operand_literal(
                    &arguments[*index],
                    actual,
                    &Type::Float(FloatType::Float32),
                    name,
                )?;
            }
            (Type::Float(FloatType::Float32), f32_member)
        };
        let operands = parameters
            .iter()
            .map(|expected| (*expected == Type::Float(FloatType::Float64)).then(|| target.clone()))
            .collect();
        self.typed_calls.insert(
            span,
            TypedCall {
                module,
                member,
                operands,
            },
        );
        Ok(Some(target))
    }
}
