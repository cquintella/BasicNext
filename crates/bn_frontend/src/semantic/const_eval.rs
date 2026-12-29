//! Compile-time constant expression evaluation for module-level `CONST`
//! declarations (`0.7.md`, BDFL decision, 2026-12-29).

#![allow(clippy::wildcard_imports)]
use super::*;

/// Maximum byte length of a compile-time concatenated string constant (DEC-70).
const MAX_CONST_STRING_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug)]
enum EvalValue {
    Integer(i128),
    Float(f64),
    String(String),
    Boolean(bool),
    Null,
    NotAvailable,
    EndOfFile,
}

impl EvalValue {
    fn into_constant_value(self) -> ConstantValue {
        match self {
            Self::Integer(value) => ConstantValue::Integer(value.to_string()),
            Self::Float(value) => ConstantValue::Float(format_const_float(value)),
            Self::String(value) => ConstantValue::String(value),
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
            ConstantValue::String(text) => Some(Self::String(text.clone())),
            ConstantValue::Boolean(flag) => Some(Self::Boolean(*flag)),
            ConstantValue::Null => Some(Self::Null),
            ConstantValue::NotAvailable => Some(Self::NotAvailable),
            ConstantValue::EndOfFile => Some(Self::EndOfFile),
        }
    }

    fn as_type(&self) -> Type {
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

/// Evaluates all resolvable module constants for one module during graph
/// construction (best-effort; errors are diagnosed strictly during module
/// semantic analysis).
pub(crate) fn evaluate_module_constants_best_effort(
    program: &Program,
    imports: &HashMap<String, ModuleId>,
    known: &HashMap<(ModuleId, String), ConstantValue>,
) -> Vec<(String, ConstantValue)> {
    let mut evaluator = ModuleConstEvaluator::new(program, imports, known);
    let names: Vec<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Constant { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut results = Vec::new();
    for name in names {
        if let Ok(value) = evaluator.eval_named(&name, Span::unknown()) {
            results.push((name, value.into_constant_value()));
        }
    }
    results
}

/// Strictly evaluates and type-checks every module `CONST` in `program`,
/// returning the resolved `(name, ConstantValue)` entries in source order.
pub(crate) fn resolve_program_constants(
    program: &Program,
    imports: &HashMap<String, ModuleId>,
    imported_constants: &HashMap<(ModuleId, String), ConstantValue>,
    resolve_type: &impl Fn(&TypeReference) -> Type,
    compatible: &impl Fn(&Type, &Type) -> bool,
) -> Result<Vec<(String, ConstantValue)>, Diagnostic> {
    let mut evaluator = ModuleConstEvaluator::new(program, imports, imported_constants);
    let mut resolved = Vec::new();
    for item in &program.items {
        let Item::Constant {
            name,
            type_ref,
            initializer,
            ..
        } = item
        else {
            continue;
        };
        let declared_ty = resolve_type(type_ref);
        let value = evaluator.eval_named(name, initializer.span)?;
        check_constant_fits_type(&value, &declared_ty, initializer)?;
        let actual_ty = value.as_type();
        if !compatible(&declared_ty, &actual_ty) {
            return Err(value_mismatch(
                &declared_ty,
                &actual_ty,
                bn_catalog::text("frontend", "msg.module_const_context"),
                initializer.span,
            ));
        }
        let finalized = finalize_for_type(value, &declared_ty);
        resolved.push((name.clone(), finalized.into_constant_value()));
    }
    Ok(resolved)
}

fn check_constant_fits_type(
    value: &EvalValue,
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
    if let EvalValue::Float(number) = *value {
        if number.is_infinite()
            && !matches!(
                initializer.kind,
                ExpressionKind::Literal(Literal::Special(_))
            )
        {
            return Err(const_error("msg.module_const_overflow", initializer.span));
        }
        if float32_destination(declared_ty) && number.is_finite() {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "checking whether an f64 constant overflows f32"
            )]
            let narrowed = number as f32;
            if !narrowed.is_finite() {
                return Err(const_error("msg.module_const_overflow", initializer.span));
            }
        }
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

struct ModuleConstEvaluator<'a> {
    declarations: HashMap<&'a str, &'a Expression>,
    imports: &'a HashMap<String, ModuleId>,
    known: &'a HashMap<(ModuleId, String), ConstantValue>,
    visiting: HashSet<&'a str>,
    memo: HashMap<&'a str, EvalValue>,
}

impl<'a> ModuleConstEvaluator<'a> {
    fn new(
        program: &'a Program,
        imports: &'a HashMap<String, ModuleId>,
        known: &'a HashMap<(ModuleId, String), ConstantValue>,
    ) -> Self {
        let mut declarations = HashMap::new();
        for item in &program.items {
            if let Item::Constant {
                name, initializer, ..
            } = item
            {
                declarations.insert(name.as_str(), initializer);
            }
        }
        Self {
            declarations,
            imports,
            known,
            visiting: HashSet::new(),
            memo: HashMap::new(),
        }
    }

    fn eval_named(&mut self, name: &str, span: Span) -> Result<EvalValue, Diagnostic> {
        if let Some(cached) = self.memo.get(name) {
            return Ok(cached.clone());
        }
        let Some((&key, &expr)) = self.declarations.get_key_value(name) else {
            return builtin_numeric_constant(name)
                .ok_or_else(|| const_error("msg.module_const_not_constant", span));
        };
        if !self.visiting.insert(key) {
            return Err(const_error("msg.module_const_cycle", span));
        }
        let result = self.eval_expr(expr);
        self.visiting.remove(key);
        let value = result?;
        self.memo.insert(key, value.clone());
        Ok(value)
    }

    fn eval_expr(&mut self, expression: &Expression) -> Result<EvalValue, Diagnostic> {
        crate::stack::guarded(|| self.eval_expr_unguarded(expression))
    }

    fn eval_expr_unguarded(&mut self, expression: &Expression) -> Result<EvalValue, Diagnostic> {
        match &expression.kind {
            ExpressionKind::Literal(literal) => eval_literal(literal, expression.span),
            ExpressionKind::Name { name } => self.eval_named(name, expression.span),
            ExpressionKind::Member { object, name } => {
                if let ExpressionKind::Name { name: alias } = &object.kind
                    && let Some(&module_id) = self.imports.get(alias)
                    && let Some(value) = self.known.get(&(module_id, name.clone()))
                    && let Some(eval) = EvalValue::from_constant_value(value)
                {
                    return Ok(eval);
                }
                Err(const_error(
                    "msg.module_const_not_constant",
                    expression.span,
                ))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.eval_expr(operand)?;
                eval_unary(operator, value, expression.span)
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                let lhs = self.eval_expr(left)?;
                let rhs = self.eval_expr(right)?;
                eval_binary(operator, lhs, rhs, expression.span)
            }
            ExpressionKind::Cast { value, type_ref } => {
                let evaluated = self.eval_expr(value)?;
                eval_cast(&evaluated, type_ref, expression.span)
            }
            _ => Err(const_error(
                "msg.module_const_not_constant",
                expression.span,
            )),
        }
    }
}

fn eval_literal(literal: &Literal, span: Span) -> Result<EvalValue, Diagnostic> {
    match literal {
        Literal::Integer(text) => bn_types::literals::parse_signed_integer(text)
            .map(EvalValue::Integer)
            .ok_or_else(|| const_error("msg.module_const_overflow", span)),
        Literal::Float(text) => parse_const_float(text)
            .map(EvalValue::Float)
            .ok_or_else(|| const_error("msg.module_const_overflow", span)),
        Literal::Special(text) => parse_const_float(text)
            .map(EvalValue::Float)
            .ok_or_else(|| const_error("msg.module_const_not_constant", span)),
        Literal::String(text) => Ok(EvalValue::String(text.clone())),
        Literal::Boolean(flag) => Ok(EvalValue::Boolean(*flag)),
        Literal::Null => Ok(EvalValue::Null),
        Literal::NotAvailable => Ok(EvalValue::NotAvailable),
        Literal::EndOfFile => Ok(EvalValue::EndOfFile),
        Literal::TypeName(_) => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_unary(operator: &str, value: EvalValue, span: Span) -> Result<EvalValue, Diagnostic> {
    match (operator, value) {
        ("Minus", EvalValue::Integer(number)) => number
            .checked_neg()
            .map(EvalValue::Integer)
            .ok_or_else(|| const_error("msg.module_const_overflow", span)),
        ("Minus", EvalValue::Float(number)) => Ok(EvalValue::Float(-number)),
        ("NOT", EvalValue::Boolean(flag)) => Ok(EvalValue::Boolean(!flag)),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_binary(
    operator: &str,
    lhs: EvalValue,
    rhs: EvalValue,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    match (lhs, rhs) {
        (EvalValue::Integer(left), EvalValue::Integer(right)) => {
            eval_int_binary(operator, left, right, span)
        }
        (EvalValue::Float(left), EvalValue::Float(right)) => {
            eval_float_binary(operator, left, right, span)
        }
        (EvalValue::Integer(left), EvalValue::Float(right)) => {
            let left_f = exact_int_to_f64(left, span)?;
            eval_float_binary(operator, left_f, right, span)
        }
        (EvalValue::Float(left), EvalValue::Integer(right)) => {
            let right_f = exact_int_to_f64(right, span)?;
            eval_float_binary(operator, left, right_f, span)
        }
        (EvalValue::String(left), EvalValue::String(right)) => {
            eval_string_binary(operator, &left, &right, span)
        }
        (EvalValue::Boolean(left), EvalValue::Boolean(right)) => {
            eval_bool_binary(operator, left, right, span)
        }
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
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
    span: Span,
) -> Result<EvalValue, Diagnostic> {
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
        "SHL" | "SHR" => {
            if !(0..64).contains(&right) {
                return Err(const_error("msg.module_const_shift_range", span));
            }
            fold_integer(operator, left, right)
                .map(EvalValue::Integer)
                .ok_or_else(|| const_error("msg.module_const_overflow", span))
        }
        "Plus" | "Minus" | "Star" | "DIV" | "Percent" | "AND" | "OR" | "XOR" | "Power" => {
            fold_integer(operator, left, right)
                .map(EvalValue::Integer)
                .ok_or_else(|| const_error("msg.module_const_overflow", span))
        }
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
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    match operator {
        "Plus" => Ok(EvalValue::Float(left + right)),
        "Minus" => Ok(EvalValue::Float(left - right)),
        "Star" => Ok(EvalValue::Float(left * right)),
        "Slash" => {
            if right == 0.0 {
                return Err(const_error("msg.module_const_div_zero", span));
            }
            Ok(EvalValue::Float(left / right))
        }
        "Power" => Ok(EvalValue::Float(left.powf(right))),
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

fn eval_string_binary(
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
            let mut joined = String::with_capacity(total);
            joined.push_str(left);
            joined.push_str(right);
            Ok(EvalValue::String(joined))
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
        "Assign" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal),
        )),
        "NotEqual" => Ok(EvalValue::Boolean(
            left.partial_cmp(&right) != Some(std::cmp::Ordering::Equal),
        )),
        _ => Err(const_error("msg.module_const_not_constant", span)),
    }
}

fn eval_cast(
    value: &EvalValue,
    type_ref: &TypeReference,
    span: Span,
) -> Result<EvalValue, Diagnostic> {
    let target = type_from_reference(type_ref);
    match (value, target) {
        (EvalValue::Integer(number), Type::Integer(kind)) => {
            let (low, high) = kind.range();
            if (low..=high).contains(number) {
                Ok(EvalValue::Integer(*number))
            } else {
                Err(const_error("msg.module_const_overflow", span))
            }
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
            Ok(EvalValue::Float(result))
        }
        (EvalValue::Float(number), Type::Float(FloatType::Float64)) => {
            Ok(EvalValue::Float(*number))
        }
        (EvalValue::Float(number), Type::Float(FloatType::Float32)) => {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "explicit FLOAT32 cast in constant expression"
            )]
            let narrowed = *number as f32;
            if number.is_finite() && !narrowed.is_finite() {
                Err(const_error("msg.module_const_overflow", span))
            } else {
                Ok(EvalValue::Float(f64::from(narrowed)))
            }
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
                Ok(EvalValue::Integer(as_int))
            } else {
                Err(const_error("msg.module_const_overflow", span))
            }
        }
        (EvalValue::Boolean(flag), Type::String) => {
            Ok(EvalValue::String(bn_types::text::boolean(*flag).into()))
        }
        (EvalValue::Integer(number), Type::String) => Ok(EvalValue::String(number.to_string())),
        (EvalValue::Float(number), Type::String) => Ok(EvalValue::String(bn_types::text::float(
            *number,
            FloatType::Float64,
        ))),
        (EvalValue::String(text), Type::String) => Ok(EvalValue::String(text.clone())),
        (EvalValue::Boolean(flag), Type::Boolean) => Ok(EvalValue::Boolean(*flag)),
        _ => Err(const_error("msg.module_const_cast", span)),
    }
}

fn builtin_numeric_constant(name: &str) -> Option<EvalValue> {
    match crate::lowering::helpers::math_constant(name)? {
        bn_ir::Constant::Integer(text) => {
            bn_types::literals::parse_signed_integer(&text).map(EvalValue::Integer)
        }
        bn_ir::Constant::Float(text) => parse_const_float(&text).map(EvalValue::Float),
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
