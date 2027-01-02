//! Compile-time constant expression evaluation for module-level `CONST`
//! declarations (`0.7.md`, BDFL decision, 2026-12-29).

#![allow(clippy::wildcard_imports)]
use super::*;

/// Maximum byte length of a single compile-time concatenated string constant.
const MAX_CONST_STRING_BYTES: usize = 1024 * 1024;
/// Maximum cumulative materialized string constant bytes per module.
const MAX_MODULE_CONST_STRING_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
enum EvalValue {
    Integer(i128),
    Float(f64),
    String(Arc<str>),
    Boolean(bool),
    Null,
    NotAvailable,
    EndOfFile,
}

#[derive(Clone, Debug)]
struct TypedEval {
    value: EvalValue,
    /// Declared static type when the value comes from a typed binding/cast
    /// (`CONST A AS INT64 = 5`), or `None` for an untyped literal/expression.
    declared_ty: Option<Type>,
}

impl TypedEval {
    const fn untyped(value: EvalValue) -> Self {
        Self {
            value,
            declared_ty: None,
        }
    }

    fn effective_type(&self) -> Type {
        if let Some(ty) = &self.declared_ty {
            return ty.clone();
        }
        self.value.literal_type()
    }
}

impl EvalValue {
    fn into_constant_value(self) -> ConstantValue {
        match self {
            Self::Integer(value) => ConstantValue::Integer(value.to_string()),
            Self::Float(value) => ConstantValue::Float(format_const_float(value)),
            Self::String(value) => ConstantValue::String(value.to_string()),
            Self::Boolean(value) => ConstantValue::Boolean(value),
            Self::Null => ConstantValue::Null,
            Self::NotAvailable => ConstantValue::NotAvailable,
            Self::EndOfFile => ConstantValue::EndOfFile,
        }
    }

    fn from_constant_value(value: &ConstantValue) -> Option<Self> {
        match value {
            ConstantValue::Integer(text) => {
                bn_types::literals::parse_signed_integer(text).map(Self::Integer)
            }
            ConstantValue::Float(text) => parse_const_float(text).map(Self::Float),
            ConstantValue::String(text) => Some(Self::String(Arc::from(text.as_str()))),
            ConstantValue::Boolean(flag) => Some(Self::Boolean(*flag)),
            ConstantValue::Null => Some(Self::Null),
            ConstantValue::NotAvailable => Some(Self::NotAvailable),
            ConstantValue::EndOfFile => Some(Self::EndOfFile),
        }
    }

    fn literal_type(&self) -> Type {
        match self {
            Self::Integer(value) => Type::IntegerLiteral(value.to_string()),
            Self::Float(_) => Type::FloatLiteral,
            Self::String(_) => Type::String,
            Self::Boolean(_) => Type::Boolean,
            Self::Null => Type::Null,
            Self::NotAvailable => Type::NotAvailable,
            Self::EndOfFile => Type::EndOfFile,
        }
    }
}

fn parse_const_float(text: &str) -> Option<f64> {
    match text {
        "NAN" => Some(f64::NAN),
        "INF" => Some(f64::INFINITY),
        "-INF" => Some(f64::NEG_INFINITY),
        other => other.parse::<f64>().ok(),
    }
}

fn format_const_float(value: f64) -> String {
    if value.is_nan() {
        "NAN".into()
    } else if value == f64::INFINITY {
        "INF".into()
    } else if value == f64::NEG_INFINITY {
        "-INF".into()
    } else {
        format!("{value:?}")
    }
}

fn target_integer_kind(ty: &Type) -> Option<IntegerType> {
    match ty {
        Type::Integer(kind) => Some(*kind),
        Type::Alternative(members) => {
            let mut found = members.iter().filter_map(|m| match m {
                Type::Integer(kind) => Some(*kind),
                _ => None,
            });
            let first = found.next()?;
            if found.next().is_none() {
                Some(first)
            } else if members.contains(&Type::Integer(IntegerType::Int32)) {
                Some(IntegerType::Int32)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Evaluates all resolvable `EXPORT CONST` items for one module during graph
/// construction (best-effort; private constants are used internally but never
/// exported into the cross-module map, and errors are diagnosed strictly during
/// module semantic analysis). Enforces the aggregate string materialization
/// budget before copying exported strings into the cross-module table.
pub(crate) fn evaluate_module_constants_best_effort(
    program: &Program,
    imports: &HashMap<String, ModuleId>,
    known: &HashMap<(ModuleId, String), ConstantValue>,
    known_exports: &HashMap<ModuleId, HashMap<String, Type>>,
) -> Vec<(String, ConstantValue)> {
    let resolve_ty = |type_ref: &TypeReference| type_from_reference(type_ref);
    let compat = |declared: &Type, actual: &Type| compatible(declared, actual);
    let mut evaluator =
        ModuleConstEvaluator::new(program, imports, known, known_exports, &resolve_ty, &compat);
    let exported_names: Vec<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Constant {
                exported: true,
                name,
                ..
            } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut results = Vec::new();
    let mut total_materialized_bytes: usize = 0;
    for name in exported_names {
        let Ok(typed) = evaluator.eval_named(&name, Span::unknown()) else {
            continue;
        };
        let Ok(materialized) =
            materialize_constant_value(typed.value, &mut total_materialized_bytes, Span::unknown())
        else {
            break;
        };
        results.push((name, materialized));
    }
    results
}

/// Strictly evaluates and type-checks every module `CONST` in `program`,
/// returning the resolved `(name, ConstantValue)` entries in source order.
pub(crate) fn resolve_program_constants(
    program: &Program,
    imports: &HashMap<String, ModuleId>,
    imported_constants: &HashMap<(ModuleId, String), ConstantValue>,
    imported_exports: &HashMap<ModuleId, HashMap<String, Type>>,
    resolve_type: &impl Fn(&TypeReference) -> Type,
    compatible_fn: &impl Fn(&Type, &Type) -> bool,
) -> Result<Vec<(String, ConstantValue)>, Diagnostic> {
    let mut evaluator = ModuleConstEvaluator::new(
        program,
        imports,
        imported_constants,
        imported_exports,
        resolve_type,
        compatible_fn,
    );
    let mut resolved = Vec::new();
    let mut total_materialized_bytes: usize = 0;
    for item in &program.items {
        let Item::Constant {
            name, initializer, ..
        } = item
        else {
            continue;
        };
        let typed = evaluator.eval_named(name, initializer.span)?;
        let materialized = materialize_constant_value(
            typed.value,
            &mut total_materialized_bytes,
            initializer.span,
        )?;
        resolved.push((name.clone(), materialized));
    }
    Ok(resolved)
}

fn materialize_constant_value(
    value: EvalValue,
    total_materialized_bytes: &mut usize,
    span: Span,
) -> Result<ConstantValue, Diagnostic> {
    if let EvalValue::String(ref text) = value {
        *total_materialized_bytes = total_materialized_bytes.saturating_add(text.len());
        if *total_materialized_bytes > MAX_MODULE_CONST_STRING_BYTES {
            return Err(const_error("msg.module_const_string_limit", span));
        }
    }
    Ok(value.into_constant_value())
}

fn check_integer_in_range(value: i128, kind: IntegerType, span: Span) -> Result<(), Diagnostic> {
    let (low, high) = kind.range();
    if (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(const_error("msg.module_const_overflow", span))
    }
}

fn check_constant_fits_type(
    evaluated: &TypedEval,
    declared_ty: &Type,
    initializer: &Expression,
) -> Result<(), Diagnostic> {
    if matches!(&initializer.kind, ExpressionKind::Literal(_)) {
        let context = bn_catalog::text("frontend", "msg.floating_point_literal");
        check_float_literal(initializer, FloatType::Float64, context)?;
        if float32_destination(declared_ty) {
            check_float_literal(initializer, FloatType::Float32, context)?;
        }
        return Ok(());
    }
    match evaluated.value {
        EvalValue::Integer(number) => {
            if let Some(Type::Integer(kind)) = evaluated.declared_ty {
                check_integer_in_range(number, kind, initializer.span)?;
            }
            if let Some(kind) = target_integer_kind(declared_ty) {
                check_integer_in_range(number, kind, initializer.span)?;
            }
        }
        EvalValue::Float(number) if float32_destination(declared_ty) && number.is_finite() => {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "checking whether an f64 constant overflows f32"
            )]
            let narrowed = number as f32;
            if !narrowed.is_finite() {
                return Err(const_error("msg.module_const_overflow", initializer.span));
            }
        }
        _ => {}
    }
    Ok(())
}

fn finalize_for_type(value: EvalValue, declared_ty: &Type) -> EvalValue {
    match (value, declared_ty) {
        (EvalValue::Integer(number), Type::Float(kind)) => {
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "compatibility already checked exact integer-to-float representability"
            )]
            let converted = match kind {
                FloatType::Float32 => f64::from(number as f32),
                FloatType::Float64 => number as f64,
            };
            EvalValue::Float(converted)
        }
        (EvalValue::Float(number), Type::Float(FloatType::Float32)) => {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "explicit FLOAT32 destination narrows f64 to f32"
            )]
            let narrowed = f64::from(number as f32);
            EvalValue::Float(narrowed)
        }
        (other, _) => other,
    }
}

struct ConstDecl<'a> {
    type_ref: &'a TypeReference,
    initializer: &'a Expression,
}

struct ModuleConstEvaluator<'a, R, C> {
    declarations: HashMap<&'a str, ConstDecl<'a>>,
    imports: &'a HashMap<String, ModuleId>,
    known: &'a HashMap<(ModuleId, String), ConstantValue>,
    known_exports: &'a HashMap<ModuleId, HashMap<String, Type>>,
    resolve_type: &'a R,
    compatible_fn: &'a C,
    visiting: HashSet<&'a str>,
    memo: HashMap<&'a str, TypedEval>,
    imported_memo: HashMap<(ModuleId, String), TypedEval>,
    total_allocated_string_bytes: usize,
}

impl<'a, R, C> ModuleConstEvaluator<'a, R, C>
where
    R: Fn(&TypeReference) -> Type,
    C: Fn(&Type, &Type) -> bool,
{
    fn new(
        program: &'a Program,
        imports: &'a HashMap<String, ModuleId>,
        known: &'a HashMap<(ModuleId, String), ConstantValue>,
        known_exports: &'a HashMap<ModuleId, HashMap<String, Type>>,
        resolve_type: &'a R,
        compatible_fn: &'a C,
    ) -> Self {
        let mut declarations = HashMap::new();
        for item in &program.items {
            if let Item::Constant {
                name,
                type_ref,
                initializer,
                ..
            } = item
            {
                declarations.insert(
                    name.as_str(),
                    ConstDecl {
                        type_ref,
                        initializer,
                    },
                );
            }
        }
        Self {
            declarations,
            imports,
            known,
            known_exports,
            resolve_type,
            compatible_fn,
            visiting: HashSet::new(),
            memo: HashMap::new(),
            imported_memo: HashMap::new(),
            total_allocated_string_bytes: 0,
        }
    }

    fn charge_string_bytes(&mut self, bytes: usize, span: Span) -> Result<(), Diagnostic> {
        self.total_allocated_string_bytes = self.total_allocated_string_bytes.saturating_add(bytes);
        if self.total_allocated_string_bytes > MAX_MODULE_CONST_STRING_BYTES {
            return Err(const_error("msg.module_const_string_limit", span));
        }
        Ok(())
    }

    fn eval_named(&mut self, name: &str, span: Span) -> Result<TypedEval, Diagnostic> {
        if let Some(cached) = self.memo.get(name) {
            return Ok(cached.clone());
        }
        let Some((&key, decl)) = self.declarations.get_key_value(name) else {
            return builtin_numeric_constant(name)
                .ok_or_else(|| const_error("msg.module_const_not_constant", span));
        };
        let type_ref = decl.type_ref;
        let initializer = decl.initializer;
        if !self.visiting.insert(key) {
            return Err(const_error("msg.module_const_cycle", span));
        }
        let declared_ty = (self.resolve_type)(type_ref);
        let shift_kind = target_integer_kind(&declared_ty);
        let eval_result = self.eval_expr(initializer, shift_kind);
        self.visiting.remove(key);
        let evaluated = eval_result?;
        check_constant_fits_type(&evaluated, &declared_ty, initializer)?;
        let actual_ty = evaluated.effective_type();
        if !(self.compatible_fn)(&declared_ty, &actual_ty) {
            return Err(value_mismatch(
                &declared_ty,
                &actual_ty,
                bn_catalog::text("frontend", "msg.module_const_context"),
                initializer.span,
            ));
        }
        let finalized = TypedEval {
            value: finalize_for_type(evaluated.value, &declared_ty),
            declared_ty: Some(declared_ty),
        };
        self.memo.insert(key, finalized.clone());
        Ok(finalized)
    }

    fn eval_expr(
        &mut self,
        expression: &Expression,
        target_int: Option<IntegerType>,
    ) -> Result<TypedEval, Diagnostic> {
        crate::stack::guarded(|| self.eval_expr_unguarded(expression, target_int))
    }

    fn eval_expr_unguarded(
        &mut self,
        expression: &Expression,
        target_int: Option<IntegerType>,
    ) -> Result<TypedEval, Diagnostic> {
        match &expression.kind {
            ExpressionKind::Literal(literal) => {
                let value = eval_literal(literal, expression.span)?;
                if let EvalValue::String(ref text) = value {
                    self.charge_string_bytes(text.len(), expression.span)?;
                }
                Ok(TypedEval::untyped(value))
            }
            ExpressionKind::Name { name } => self.eval_named(name, expression.span),
            ExpressionKind::Member { object, name } => {
                if let ExpressionKind::Name { name: alias } = &object.kind
                    && let Some(&module_id) = self.imports.get(alias)
                {
                    let key = (module_id, name.clone());
                    if let Some(cached) = self.imported_memo.get(&key) {
                        return Ok(cached.clone());
                    }
                    if let Some(value) = self.known.get(&key)
                        && let Some(eval) = EvalValue::from_constant_value(value)
                    {
                        if let EvalValue::String(ref text) = eval {
                            self.charge_string_bytes(text.len(), expression.span)?;
                        }
                        let declared_ty = self
                            .known_exports
                            .get(&module_id)
                            .and_then(|exports| exports.get(name))
                            .cloned();
                        let typed = TypedEval {
                            value: eval,
                            declared_ty,
                        };
                        self.imported_memo.insert(key, typed.clone());
                        return Ok(typed);
                    }
                }
                Err(const_error(
                    "msg.module_const_not_constant",
                    expression.span,
                ))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.eval_expr(operand, target_int)?;
                eval_unary(operator, value, expression.span)
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                let lhs = self.eval_expr(left, target_int)?;
                let rhs = self.eval_expr(right, target_int)?;
                self.eval_binary(operator, lhs, rhs, target_int, expression.span)
            }
            ExpressionKind::Cast { value, type_ref } => {
                let evaluated = self.eval_expr(value, target_int)?;
                let cast = eval_cast(&evaluated, type_ref, expression.span)?;
                if let EvalValue::String(ref text) = cast.value {
                    self.charge_string_bytes(text.len(), expression.span)?;
                }
                Ok(cast)
            }
            _ => Err(const_error(
                "msg.module_const_not_constant",
                expression.span,
            )),
        }
    }

    fn eval_binary(
        &mut self,
        operator: &str,
        lhs: TypedEval,
        rhs: TypedEval,
        target_int: Option<IntegerType>,
        span: Span,
    ) -> Result<TypedEval, Diagnostic> {
        match (&lhs.value, &rhs.value) {
            (EvalValue::Integer(left), EvalValue::Integer(right)) => {
                let int_ty =
                    common_integer_type(lhs.declared_ty.as_ref(), rhs.declared_ty.as_ref(), span)?;
                if let Some(kind) = int_ty {
                    if lhs.declared_ty.is_none() {
                        check_integer_in_range(*left, kind, span)?;
                    }
                    if rhs.declared_ty.is_none() {
                        check_integer_in_range(*right, kind, span)?;
                    }
                }
                let effective_width = int_ty.or(target_int).unwrap_or(IntegerType::Int32);
                let result = eval_int_binary(operator, *left, *right, effective_width, span)?;
                if let (EvalValue::Integer(number), Some(kind)) = (&result, int_ty) {
                    check_integer_in_range(*number, kind, span)?;
                }
                let declared_ty = match result {
                    EvalValue::Integer(_) => int_ty.map(Type::Integer),
                    EvalValue::Float(_) => Some(Type::Float(FloatType::Float64)),
                    EvalValue::Boolean(_) => Some(Type::Boolean),
                    _ => None,
                };
                Ok(TypedEval {
                    value: result,
                    declared_ty,
                })
            }
            (EvalValue::Float(left), EvalValue::Float(right)) => {
                let float_ty =
                    common_float_type(lhs.declared_ty.as_ref(), rhs.declared_ty.as_ref(), span)?;
                let result = eval_float_binary(operator, *left, *right, float_ty, span)?;
                let declared_ty = match result {
                    EvalValue::Float(_) => float_ty.map(Type::Float),
                    EvalValue::Boolean(_) => Some(Type::Boolean),
                    _ => None,
                };
                Ok(TypedEval {
                    value: result,
                    declared_ty,
                })
            }
            (EvalValue::Integer(left), EvalValue::Float(right)) => {
                if lhs.declared_ty.is_some() {
                    return Err(const_error("msg.module_const_not_constant", span));
                }
                let float_ty = match rhs.declared_ty {
                    Some(Type::Float(kind)) => Some(kind),
                    _ => None,
                };
                let left_f = exact_int_to_f64(*left, span)?;
                let result = eval_float_binary(operator, left_f, *right, float_ty, span)?;
                let declared_ty = match result {
                    EvalValue::Float(_) => rhs.declared_ty,
                    EvalValue::Boolean(_) => Some(Type::Boolean),
                    _ => None,
                };
                Ok(TypedEval {
                    value: result,
                    declared_ty,
                })
            }
            (EvalValue::Float(left), EvalValue::Integer(right)) => {
                if rhs.declared_ty.is_some() {
                    return Err(const_error("msg.module_const_not_constant", span));
                }
                let float_ty = match lhs.declared_ty {
                    Some(Type::Float(kind)) => Some(kind),
                    _ => None,
                };
                let right_f = exact_int_to_f64(*right, span)?;
                let result = eval_float_binary(operator, *left, right_f, float_ty, span)?;
                let declared_ty = match result {
                    EvalValue::Float(_) => lhs.declared_ty,
                    EvalValue::Boolean(_) => Some(Type::Boolean),
                    _ => None,
                };
                Ok(TypedEval {
                    value: result,
                    declared_ty,
                })
            }
            (EvalValue::String(left), EvalValue::String(right)) => {
                let result = self.eval_string_binary(operator, left, right, span)?;
                Ok(TypedEval::untyped(result))
            }
            (EvalValue::Boolean(left), EvalValue::Boolean(right)) => {
                let result = eval_bool_binary(operator, *left, *right, span)?;
                Ok(TypedEval::untyped(result))
            }
            _ => Err(const_error("msg.module_const_not_constant", span)),
        }
    }

    fn eval_string_binary(
        &mut self,
        operator: &str,
        left: &str,
        right: &str,
        span: Span,
    ) -> Result<EvalValue, Diagnostic> {
        match operator {
            "Plus" => {
                let total = left.len().saturating_add(right.len());
                if total > MAX_CONST_STRING_BYTES {
                    return Err(const_error("msg.module_const_string_limit", span));
                }
                self.charge_string_bytes(total, span)?;
                let mut joined = String::with_capacity(total);
                joined.push_str(left);
                joined.push_str(right);
                Ok(EvalValue::String(Arc::from(joined)))
            }
            "Assign" => Ok(EvalValue::Boolean(left == right)),
            "NotEqual" => Ok(EvalValue::Boolean(left != right)),
            "Less" => Ok(EvalValue::Boolean(left.as_bytes() < right.as_bytes())),
            "LessEqual" => Ok(EvalValue::Boolean(left.as_bytes() <= right.as_bytes())),
            "Greater" => Ok(EvalValue::Boolean(left.as_bytes() > right.as_bytes())),
            "GreaterEqual" => Ok(EvalValue::Boolean(left.as_bytes() >= right.as_bytes())),
            _ => Err(const_error("msg.module_const_not_constant", span)),
        }
    }
}

fn common_integer_type(
    left: Option<&Type>,
    right: Option<&Type>,
    span: Span,
) -> Result<Option<IntegerType>, Diagnostic> {
    match (left, right) {
        (Some(Type::Integer(a)), Some(Type::Integer(b))) if a == b => Ok(Some(*a)),
        (Some(Type::Integer(_)), Some(Type::Integer(_))) => {
            Err(const_error("msg.module_const_not_constant", span))
        }
        (Some(Type::Integer(a)), None) | (None, Some(Type::Integer(a))) => Ok(Some(*a)),
        (None, None) => Ok(None),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn common_float_type(
    left: Option<&Type>,
    right: Option<&Type>,
    span: Span,
) -> Result<Option<FloatType>, Diagnostic> {
    match (left, right) {
        (Some(Type::Float(a)), Some(Type::Float(b))) if a == b => Ok(Some(*a)),
        (Some(Type::Float(_)), Some(Type::Float(_))) => {
            Err(const_error("msg.module_const_not_constant", span))
        }
        (Some(Type::Float(a)), None) | (None, Some(Type::Float(a))) => Ok(Some(*a)),
        (None, None) => Ok(None),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_literal(literal: &Literal, span: Span) -> Result<EvalValue, Diagnostic> {
    match literal {
        Literal::Integer(text) => bn_types::literals::parse_signed_integer(text)
            .map(EvalValue::Integer)
            .ok_or_else(|| const_error("msg.module_const_overflow", span)),
        Literal::Float(text) => parse_const_float(text)
            .filter(|value| value.is_finite())
            .map(EvalValue::Float)
            .ok_or_else(|| const_error("msg.module_const_overflow", span)),
        Literal::Special(text) => parse_const_float(text)
            .map(EvalValue::Float)
            .ok_or_else(|| const_error("msg.module_const_not_constant", span)),
        Literal::String(text) => Ok(EvalValue::String(Arc::from(text.as_str()))),
        Literal::Boolean(flag) => Ok(EvalValue::Boolean(*flag)),
        Literal::Null => Ok(EvalValue::Null),
        Literal::NotAvailable => Ok(EvalValue::NotAvailable),
        Literal::EndOfFile => Ok(EvalValue::EndOfFile),
        Literal::TypeName(_) => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_unary(operator: &str, operand: TypedEval, span: Span) -> Result<TypedEval, Diagnostic> {
    let declared_ty = operand.declared_ty;
    let value = match (operator, operand.value) {
        ("Minus", EvalValue::Integer(number)) => {
            let negated = number
                .checked_neg()
                .ok_or_else(|| const_error("msg.module_const_overflow", span))?;
            if let Some(Type::Integer(kind)) = declared_ty {
                check_integer_in_range(negated, kind, span)?;
            }
            EvalValue::Integer(negated)
        }
        ("Minus", EvalValue::Float(number)) => {
            let negated = match declared_ty {
                Some(Type::Float(FloatType::Float32)) => {
                    #[allow(
                        clippy::cast_possible_truncation,
                        reason = "FLOAT32 unary negation operates in f32 precision"
                    )]
                    let narrowed = -(number as f32);
                    f64::from(narrowed)
                }
                _ => -number,
            };
            EvalValue::Float(negated)
        }
        ("NOT", EvalValue::Boolean(flag)) => EvalValue::Boolean(!flag),
        _ => return Err(const_error("msg.module_const_not_constant", span)),
    };
    Ok(TypedEval { value, declared_ty })
}

fn exact_int_to_f64(value: i128, span: Span) -> Result<f64, Diagnostic> {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "exact round-trip check matching 0.7.md numeric literal rule"
    )]
    let float = value as f64;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "exact round-trip check matching 0.7.md numeric literal rule"
    )]
    if (float as i128) == value {
        Ok(float)
    } else {
        Err(const_error("msg.module_const_overflow", span))
    }
}

fn eval_int_binary(
    operator: &str,
    left: i128,
    right: i128,
    shift_kind: IntegerType,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    let width = u32::from(shift_kind.width());
    match operator {
        "DIV" | "Percent" if right == 0 => Err(const_error("msg.module_const_div_zero", span)),
        "Slash" => {
            if right == 0 {
                return Err(const_error("msg.module_const_div_zero", span));
            }
            let l = exact_int_to_f64(left, span)?;
            let r = exact_int_to_f64(right, span)?;
            Ok(EvalValue::Float(l / r))
        }
        "SHL" => {
            let count = u32::try_from(right)
                .ok()
                .filter(|&c| c < width)
                .ok_or_else(|| const_error("msg.module_const_shift_range", span))?;
            let shifted = left
                .checked_shl(count)
                .filter(|&v| (v >> count) == left)
                .ok_or_else(|| const_error("msg.module_const_overflow", span))?;
            Ok(EvalValue::Integer(shifted))
        }
        "SHR" => {
            let count = u32::try_from(right)
                .ok()
                .filter(|&c| c < width)
                .ok_or_else(|| const_error("msg.module_const_shift_range", span))?;
            let mask = (1_u128 << width) - 1;
            let shifted = ((left.cast_unsigned() & mask) >> count).cast_signed();
            Ok(EvalValue::Integer(shifted))
        }
        "Plus" | "Minus" | "Star" | "DIV" | "Percent" | "AND" | "OR" | "XOR" | "Power" => {
            fold_integer(operator, left, right)
                .map(EvalValue::Integer)
                .ok_or_else(|| const_error("msg.module_const_overflow", span))
        }
        "Assign" => Ok(EvalValue::Boolean(left == right)),
        "NotEqual" => Ok(EvalValue::Boolean(left != right)),
        "Less" => Ok(EvalValue::Boolean(left < right)),
        "LessEqual" => Ok(EvalValue::Boolean(left <= right)),
        "Greater" => Ok(EvalValue::Boolean(left > right)),
        "GreaterEqual" => Ok(EvalValue::Boolean(left >= right)),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn narrow_to_f32_checked(value: f64, span: Span) -> Result<f32, Diagnostic> {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "FLOAT32 operation coerces operands to f32 and checks finite overflow"
    )]
    let narrowed = value as f32;
    if value.is_finite() && !narrowed.is_finite() {
        Err(const_error("msg.module_const_overflow", span))
    } else {
        Ok(narrowed)
    }
}

fn eval_float32_binary(
    operator: &str,
    left: f64,
    right: f64,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    let l = narrow_to_f32_checked(left, span)?;
    let r = narrow_to_f32_checked(right, span)?;
    let checked = |result: f32| -> Result<EvalValue, Diagnostic> {
        if l.is_finite() && r.is_finite() && result.is_infinite() {
            Err(const_error("msg.module_const_overflow", span))
        } else {
            Ok(EvalValue::Float(f64::from(result)))
        }
    };
    match operator {
        "Plus" => checked(l + r),
        "Minus" => checked(l - r),
        "Star" => checked(l * r),
        "Slash" => {
            if r == 0.0 {
                return Err(const_error("msg.module_const_div_zero", span));
            }
            checked(l / r)
        }
        "Power" => checked(l.powf(r)),
        "Assign" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal),
        )),
        "NotEqual" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) != Some(std::cmp::Ordering::Equal),
        )),
        "Less" => Ok(EvalValue::Boolean(left < right)),
        "LessEqual" => Ok(EvalValue::Boolean(left <= right)),
        "Greater" => Ok(EvalValue::Boolean(left > right)),
        "GreaterEqual" => Ok(EvalValue::Boolean(left >= right)),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_float_binary(
    operator: &str,
    left: f64,
    right: f64,
    float_ty: Option<FloatType>,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    if float_ty == Some(FloatType::Float32) {
        return eval_float32_binary(operator, left, right, span);
    }
    let checked = |result: f64| -> Result<EvalValue, Diagnostic> {
        if left.is_finite() && right.is_finite() && result.is_infinite() {
            Err(const_error("msg.module_const_overflow", span))
        } else {
            Ok(EvalValue::Float(result))
        }
    };
    match operator {
        "Plus" => checked(left + right),
        "Minus" => checked(left - right),
        "Star" => checked(left * right),
        "Slash" => {
            if right == 0.0 {
                return Err(const_error("msg.module_const_div_zero", span));
            }
            checked(left / right)
        }
        "Power" => checked(left.powf(right)),
        "Assign" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal),
        )),
        "NotEqual" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) != Some(std::cmp::Ordering::Equal),
        )),
        "Less" => Ok(EvalValue::Boolean(left < right)),
        "LessEqual" => Ok(EvalValue::Boolean(left <= right)),
        "Greater" => Ok(EvalValue::Boolean(left > right)),
        "GreaterEqual" => Ok(EvalValue::Boolean(left >= right)),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_bool_binary(
    operator: &str,
    left: bool,
    right: bool,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    match operator {
        "AND" => Ok(EvalValue::Boolean(left && right)),
        "OR" => Ok(EvalValue::Boolean(left || right)),
        "XOR" => Ok(EvalValue::Boolean(left ^ right)),
        "Assign" => Ok(EvalValue::Boolean(left == right)),
        "NotEqual" => Ok(EvalValue::Boolean(left != right)),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_cast(
    operand: &TypedEval,
    type_ref: &TypeReference,
    span: Span,
) -> Result<TypedEval, Diagnostic> {
    let value = &operand.value;
    let source_float_kind = match operand.declared_ty {
        Some(Type::Float(kind)) => kind,
        _ => FloatType::Float64,
    };
    let target = type_from_reference(type_ref);
    let evaluated = match (value, &target) {
        (EvalValue::Integer(number), Type::Integer(kind)) => {
            check_integer_in_range(*number, *kind, span)?;
            EvalValue::Integer(*number)
        }
        (EvalValue::Integer(number), Type::Float(kind)) => {
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "explicit numeric cast in constant expression"
            )]
            let result = match kind {
                FloatType::Float32 => f64::from(*number as f32),
                FloatType::Float64 => *number as f64,
            };
            EvalValue::Float(result)
        }
        (EvalValue::Float(number), Type::Float(FloatType::Float64)) => EvalValue::Float(*number),
        (EvalValue::Float(number), Type::Float(FloatType::Float32)) => {
            let narrowed = narrow_to_f32_checked(*number, span)?;
            EvalValue::Float(f64::from(narrowed))
        }
        (EvalValue::Float(number), Type::Integer(kind)) if number.is_finite() => {
            let truncated = number.trunc();
            #[allow(
                clippy::cast_possible_truncation,
                reason = "explicit float-to-integer cast range-checked immediately"
            )]
            let as_int = truncated as i128;
            let (low, high) = kind.range();
            #[allow(
                clippy::cast_precision_loss,
                reason = "comparing truncated f64 against integer type bounds"
            )]
            if truncated >= low as f64 && truncated <= high as f64 && (low..=high).contains(&as_int)
            {
                EvalValue::Integer(as_int)
            } else {
                return Err(const_error("msg.module_const_overflow", span));
            }
        }
        (EvalValue::Boolean(flag), Type::String) => {
            EvalValue::String(Arc::from(bn_types::text::boolean(*flag)))
        }
        (EvalValue::Integer(number), Type::String) => {
            EvalValue::String(Arc::from(number.to_string()))
        }
        (EvalValue::Float(number), Type::String) => {
            EvalValue::String(Arc::from(bn_types::text::float(*number, source_float_kind)))
        }
        (EvalValue::String(text), Type::String) => EvalValue::String(Arc::clone(text)),
        (EvalValue::Boolean(flag), Type::Boolean) => EvalValue::Boolean(*flag),
        _ => return Err(const_error("msg.module_const_cast", span)),
    };
    Ok(TypedEval {
        value: evaluated,
        declared_ty: Some(target),
    })
}

fn builtin_numeric_constant(name: &str) -> Option<TypedEval> {
    match crate::lowering::constants::math_constant(name)? {
        bn_ir::Constant::Integer(text) => bn_types::literals::parse_signed_integer(&text)
            .map(|value| TypedEval::untyped(EvalValue::Integer(value))),
        bn_ir::Constant::Float(text) => {
            parse_const_float(&text).map(|value| TypedEval::untyped(EvalValue::Float(value)))
        }
        _ => None,
    }
}

fn const_error(expected_key: &str, span: Span) -> Diagnostic {
    type_mismatch(
        bn_catalog::text("frontend", expected_key),
        bn_catalog::text("frontend", "msg.module_const_expected_value"),
        bn_catalog::text("frontend", "msg.module_const_context"),
        span,
    )
}
