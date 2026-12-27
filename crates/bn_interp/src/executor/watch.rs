// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Evaluates an expression a debugger asks about the paused frame
//! (`language/0.7/ide-tooling.md`, "Expressions in the debugger") with the
//! operators the program itself uses. It borrows the executor without
//! changing it, so no reference is counted and no code of the program runs.

#![allow(clippy::wildcard_imports)]
use super::*;
use bn_ir::watch::{OperationType, Watch};

/// The frame a debugger is paused in, and the typing rule of the operators.
pub(super) struct WatchScope<'a> {
    pub(super) function: &'a Function,
    pub(super) symbols: &'a SymbolSlots,
    pub(super) operation: OperationType,
    /// The statement the program is paused at, where an error is reported.
    pub(super) span: Span,
}

/// A value and its type: a number literal keeps its literal type until it
/// meets another operand.
struct Operand {
    value: Value,
    ty: Type,
    alternative: Option<Type>,
}

/// Stack an expression may use past what the calls of the program may: half of
/// what `stack.rs` leaves free on the smallest thread that runs BN code.
const WATCH_STACK: usize = 512 * 1024;

impl Operand {
    fn new(value: Value) -> Self {
        let ty = scalar_type(&value).unwrap_or(Type::Unknown);
        Self {
            value,
            ty,
            alternative: None,
        }
    }

    fn with_declaration(mut self, ty: Option<&Type>) -> Self {
        self.alternative = ty.filter(|ty| matches!(ty, Type::Alternative(_))).cloned();
        self
    }

    fn alternative_comparison_value(
        self,
        other: Option<&Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let Some(Type::Alternative(members)) = other
            && let Some(class) = bn_types::literals::NumericClass::of_literal(&self.ty)
        {
            let target =
                bn_types::literals::numeric_alternative(members, class).ok_or_else(|| {
                    super::type_mismatch(
                        bn_catalog::text("protocol", "debug.unambiguous_numeric_member"),
                        bn_catalog::text("protocol", "debug.numeric_literal"),
                        "debugger",
                        span,
                    )
                })?;
            return coerce(self.value, target, span);
        }
        Ok(self.value)
    }

    const fn is_scalar(&self) -> bool {
        !matches!(self.ty, Type::Unknown)
    }

    /// The value, a float literal rounded to the type of the `FLOAT32`
    /// beside it (0.7.md, "Numeric operands").
    fn beside(self, other: &Type) -> Value {
        match (&self.ty, other, &self.value) {
            (Type::FloatLiteral, Type::Float(kind), Value::Float(value, _)) => {
                float_value(*value, *kind)
            }
            _ => self.value,
        }
    }
}

fn scalar_type(value: &Value) -> Option<Type> {
    match value {
        Value::Integer(_, kind) => Some(Type::Integer(*kind)),
        Value::Float(_, kind) => Some(Type::Float(*kind)),
        Value::Boolean(_) => Some(Type::Boolean),
        Value::String(_) => Some(Type::String),
        _ => None,
    }
}

impl Executor<'_, '_> {
    /// The value of `watch` in the paused frame, as a debugger shows it.
    pub(super) fn watch(
        &self,
        watch: &Watch,
        scope: &WatchScope<'_>,
    ) -> Result<crate::DebugAnswer, Diagnostic> {
        let value = self.watched(watch, scope)?.value;
        let shown = self.debug_value(&value);
        Ok(crate::DebugAnswer {
            printed: match &value {
                Value::Object { .. } => shown.clone(),
                other => crate::render::render(other),
            },
            truth: match value {
                Value::Boolean(truth) => Some(truth),
                _ => None,
            },
            shown,
        })
    }

    fn watched(&self, watch: &Watch, scope: &WatchScope<'_>) -> Result<Operand, Diagnostic> {
        let span = scope.span;
        // The program may stop with all the stack its calls may use taken.
        let used = self.stack_base.abs_diff(crate::stack_address());
        if used > self.stack_budget.saturating_add(WATCH_STACK) {
            return Err(crate::stack_overflow("debugger", span));
        }
        match watch {
            Watch::Constant { value, ty } => watched_constant(value, ty, span),
            Watch::Name(name) => self
                .watched_binding(name, scope)
                .ok_or_else(|| super::name_not_found(name, "debugger", span)),
            Watch::Member { object, name } => {
                if let Watch::Name(class) = &**object
                    && self.watched_binding(class, scope).is_none()
                {
                    return self.watched_static(class, name, scope);
                }
                let object = self.watched(object, scope)?.value;
                let owner = match &object {
                    Value::Object { class, .. } => Some(class.as_ref()),
                    Value::Record { record } => Some(record.type_name().as_ref()),
                    Value::Null => {
                        return Err(runtime_error(
                            bn_diag::DiagId::NULL_POINTER_ACCESS,
                            bn_catalog::text("protocol", "debug.member_of_null"),
                            span,
                        ));
                    }
                    _ => None,
                };
                let field = owner.and_then(|owner| self.module.field_ref(owner, name));
                if owner.is_some() && field.is_none() {
                    return Err(super::name_not_found(name, "debugger", span));
                }
                let declared = field.as_ref().and_then(|field| {
                    self.module
                        .field_layouts
                        .get(&field.owner)?
                        .fields
                        .get(field.slot.value() as usize)
                        .map(|entry| &entry.ty)
                });
                let value = self.member_of(&object, name, field.as_ref(), span)?;
                Ok(Operand::new(value).with_declaration(declared))
            }
            Watch::Index { object, index } => {
                let object = self.watched(object, scope)?.value;
                let index = integer(&self.watched(index, scope)?.value, span)?.0;
                self.index_value(&object, index, span).map(Operand::new)
            }
            Watch::Unary { operator, operand } => {
                let operand = self.watched(operand, scope)?;
                let ty = scalar_type(&operand.value).unwrap_or(Type::Unknown);
                let value = unary(*operator, &operand.value, &ty, span)?;
                // A negated float literal is a literal still.
                let ty = match operand.ty {
                    Type::FloatLiteral => Type::FloatLiteral,
                    _ => ty,
                };
                Ok(Operand {
                    value,
                    ty,
                    alternative: None,
                })
            }
            Watch::Binary {
                operator,
                left,
                right,
            } => self.watched_operation(*operator, left, right, scope),
            Watch::Is { value, test } => {
                let test = self
                    .watched_test(test, scope)
                    .ok_or_else(|| super::name_not_found(test, "debugger", span))?;
                let value = self.watched(value, scope)?.value;
                let value = self.as_it_runs(&value).unwrap_or(value);
                let test = Value::Type(shared_string(test.as_str()));
                let ty = Type::Boolean;
                let module = self.module;
                binary(BinaryOp::Is, &value, &test, &ty, span, module, None).map(Operand::new)
            }
        }
    }

    fn watched_operation(
        &self,
        operator: BinaryOp,
        left: &Watch,
        right: &Watch,
        scope: &WatchScope<'_>,
    ) -> Result<Operand, Diagnostic> {
        let span = scope.span;
        let left = self.watched(left, scope)?;
        // `AND` and `OR` of `BOOLEAN` read the right operand only when it
        // decides (0.7.md, "Boolean operators").
        if let (BinaryOp::And | BinaryOp::Or, Value::Boolean(value)) = (operator, &left.value)
            && *value == (operator == BinaryOp::Or)
        {
            return Ok(left);
        }
        let right = self.watched(right, scope)?;
        let equality = matches!(operator, BinaryOp::Assign | BinaryOp::NotEqual);
        if equality && (left.alternative.is_some() || right.alternative.is_some()) {
            let left_alternative = left.alternative.clone();
            let left = left.alternative_comparison_value(right.alternative.as_ref(), span)?;
            let right = right.alternative_comparison_value(left_alternative.as_ref(), span)?;
            let operator = if operator == BinaryOp::Assign {
                BinaryOp::MemberEqual
            } else {
                BinaryOp::MemberNotEqual
            };
            return binary(
                operator,
                &left,
                &right,
                &Type::Boolean,
                span,
                self.module,
                None,
            )
            .map(Operand::new);
        }
        let ty = if equality && !(left.is_scalar() && right.is_scalar()) {
            Type::Boolean
        } else {
            (scope.operation)(operator, &left.ty, &right.ty).ok_or_else(|| {
                let shown = |operand: &Operand| self.debug_field(&operand.value);
                super::type_mismatch(
                    bn_catalog::fill(
                        "protocol",
                        "debug.operands_of",
                        &[("operator", &bn_types::operator_spelling(operator.as_str()))],
                    ),
                    format!("{}, {}", shown(&left), shown(&right)),
                    "debugger",
                    span,
                )
            })?
        };
        if ty == Type::String {
            return Err(super::type_mismatch(
                bn_catalog::text("protocol", "debug.no_text_joining"),
                bn_catalog::text("protocol", "debug.string_type"),
                "debugger",
                span,
            ));
        }
        let (left_ty, right_ty) = (left.ty.clone(), right.ty.clone());
        let (left, right) = (left.beside(&right_ty), right.beside(&left_ty));
        binary(operator, &left, &right, &ty, span, self.module, None).map(Operand::new)
    }

    /// The binding `name` of the frame. A name has one binding at a
    /// statement (0.7.md, "No shadowing").
    fn watched_binding(&self, name: &str, scope: &WatchScope<'_>) -> Option<Operand> {
        let (symbol, value) = scope.symbols.iter().find(|(symbol, _)| {
            let known = scope.function.symbol_names.get(symbol);
            known.is_some_and(|known| known == name) && self.is_reached(*symbol, scope.span)
        })?;
        let weak = self
            .ownership_frames
            .last()
            .is_some_and(|frame| frame.is_weak(symbol));
        let value = if weak {
            self.weak_read(value.clone())
        } else {
            value.clone()
        };
        Some(Operand::new(value).with_declaration(binding_type(scope.function, symbol)))
    }

    /// The `STATIC` field `class.field`, as the module of the paused function
    /// names it. Reading it does not initialize the class.
    fn watched_static(
        &self,
        class: &str,
        field: &str,
        scope: &WatchScope<'_>,
    ) -> Result<Operand, Diagnostic> {
        let class = declared_name(class, scope);
        let mut owner = Some(class.as_str());
        while let Some(name) = owner {
            if let Some(value) = self.statics.get(name, field) {
                let value = value.clone();
                let value = if self.module.static_is_weak(name, field) {
                    self.weak_read(value)
                } else {
                    value
                };
                let declaration = self
                    .module
                    .functions
                    .iter()
                    .flat_map(|function| &function.blocks)
                    .flat_map(|block| &block.instructions)
                    .find_map(|instruction| match instruction {
                        Instruction::StoreStatic { target, ty, .. }
                            if target.class == name && target.field == field =>
                        {
                            Some(ty)
                        }
                        _ => None,
                    });
                return Ok(Operand::new(value).with_declaration(declaration));
            }
            owner = self.module.class_model.bases.get(name).map(String::as_str);
        }
        let name = format!("{class}.{field}");
        Err(super::name_not_found(name, "debugger", scope.span))
    }

    /// The identity `IS` tests for the name `test`, as the module of the
    /// paused function reads it; none for a name that module does not have,
    /// which is an error, never `FALSE`.
    fn watched_test(&self, test: &str, scope: &WatchScope<'_>) -> Option<String> {
        if bn_types::scalar_test_type(test).is_some()
            || bn_types::test_word::TestWord::of(test).is_some()
        {
            return Some(test.to_owned());
        }
        let declared = declared_name(test, scope);
        (self.module.field_layouts.contains_key(&declared)
            || self.module.interfaces.contains(&declared))
        .then_some(declared)
    }
}

/// A parameter's declaration, or the type stored in a local slot.
fn binding_type(function: &Function, binding: SymbolId) -> Option<&Type> {
    function
        .parameters
        .iter()
        .find(|parameter| parameter.symbol == binding)
        .map(|parameter| &parameter.ty)
        .or_else(|| {
            function
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .find_map(|instruction| match instruction {
                    Instruction::Store { symbol, ty, .. } if *symbol == binding => Some(ty),
                    _ => None,
                })
        })
}

/// The identity of a type the module of the paused function calls `name`:
/// `#<module>.<name>` outside the program's own module.
fn declared_name(name: &str, scope: &WatchScope<'_>) -> String {
    scope
        .function
        .name
        .split_once('.')
        .map(|(module, _)| module)
        .filter(|module| module.starts_with(bn_ir::names::MODULE_PREFIX))
        .map_or_else(|| name.to_owned(), |module| format!("{module}.{name}"))
}

/// The value of a literal; an integer takes the first of `INT32`, `INT64` and
/// `UINT64` that holds it.
fn watched_constant(
    constant: &bn_ir::Constant,
    ty: &Type,
    span: Span,
) -> Result<Operand, Diagnostic> {
    let value = constant_value(constant, ty, span)?;
    let value = match value {
        Value::Integer(value, _) if matches!(ty, Type::IntegerLiteral(_)) => {
            let kind = if i32::try_from(value).is_ok() {
                IntegerType::Int32
            } else if i64::try_from(value).is_ok() {
                IntegerType::Int64
            } else {
                IntegerType::UInt64
            };
            checked_integer(Some(value), &Type::Integer(kind), span)?
        }
        other => other,
    };
    let ty = match ty {
        Type::IntegerLiteral(_) | Type::FloatLiteral => ty.clone(),
        _ => scalar_type(&value).unwrap_or(Type::Unknown),
    };
    Ok(Operand {
        value,
        ty,
        alternative: None,
    })
}
