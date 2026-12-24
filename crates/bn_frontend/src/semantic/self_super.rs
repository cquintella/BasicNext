//! Where `SELF` and `SUPER` are used.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn block_uses_self(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        Statement::Assignment { target, value, .. } => {
            expression_uses_self(target) || expression_uses_self(value)
        }
        Statement::Return { value, .. } => value.as_ref().is_some_and(expression_uses_self),
        Statement::Print { values, .. } => values.iter().any(expression_uses_self),
        Statement::Input { prompt, target, .. } => {
            prompt.as_deref().is_some_and(expression_uses_self) || expression_uses_self(target)
        }
        Statement::ClearScreen { console: value, .. }
        | Statement::Beep { console: value, .. }
        | Statement::Release { value, .. }
        | Statement::Stop { code: value, .. }
        | Statement::Call {
            expression: value, ..
        } => expression_uses_self(value),
        Statement::Binding { initializer, .. } => {
            initializer.as_ref().is_some_and(expression_uses_self)
        }
        Statement::Destructuring { source, .. } => expression_uses_self(source),
        Statement::If {
            branches,
            otherwise,
            ..
        } => {
            branches.iter().any(|branch| {
                expression_uses_self(&branch.condition) || block_uses_self(&branch.body.statements)
            }) || otherwise
                .as_ref()
                .is_some_and(|block| block_uses_self(&block.statements))
        }
        Statement::While {
            condition, body, ..
        }
        | Statement::Repeat {
            condition, body, ..
        } => expression_uses_self(condition) || block_uses_self(&body.statements),
        Statement::For { body, .. }
        | Statement::MemberFunction {
            body: Some(body), ..
        } => block_uses_self(&body.statements),
        _ => false,
    })
}

pub(crate) fn statement_uses_super(statement: &Statement) -> bool {
    match statement {
        Statement::Assignment { target, value, .. } => {
            expression_uses_super(target) || expression_uses_super(value)
        }
        Statement::Return { value, .. } => value.as_ref().is_some_and(expression_uses_super),
        Statement::Print { values, .. } => values.iter().any(expression_uses_super),
        Statement::Input { prompt, target, .. } => {
            prompt.as_deref().is_some_and(expression_uses_super) || expression_uses_super(target)
        }
        Statement::ClearScreen { console, .. }
        | Statement::Beep { console, .. }
        | Statement::Release { value: console, .. }
        | Statement::Stop { code: console, .. }
        | Statement::Call {
            expression: console,
            ..
        } => expression_uses_super(console),
        Statement::Binding { initializer, .. } => {
            initializer.as_ref().is_some_and(expression_uses_super)
        }
        Statement::Destructuring { source, .. } => expression_uses_super(source),
        Statement::If {
            branches,
            otherwise,
            ..
        } => {
            branches.iter().any(|branch| {
                expression_uses_super(&branch.condition)
                    || statement_block_uses_super(&branch.body.statements)
            }) || otherwise
                .as_ref()
                .is_some_and(|body| statement_block_uses_super(&body.statements))
        }
        Statement::While {
            condition, body, ..
        }
        | Statement::Repeat {
            condition, body, ..
        } => expression_uses_super(condition) || statement_block_uses_super(&body.statements),
        Statement::For { body, .. }
        | Statement::MemberFunction {
            body: Some(body), ..
        } => statement_block_uses_super(&body.statements),
        _ => false,
    }
}

/// Span of the first `SUPER` in `statement` used outside `SUPER(...)` or
/// `SUPER.Name(...)`; `None` when every use is valid.
pub(crate) fn statement_invalid_super(statement: &Statement) -> Option<Span> {
    let any = |values: &[Statement]| values.iter().find_map(statement_invalid_super);
    match statement {
        Statement::Assignment { target, value, .. } => {
            expression_invalid_super(target).or_else(|| expression_invalid_super(value))
        }
        Statement::Return { value, .. } => value.as_ref().and_then(expression_invalid_super),
        Statement::Print { values, .. } => values.iter().find_map(expression_invalid_super),
        Statement::Input { prompt, target, .. } => prompt
            .as_deref()
            .and_then(expression_invalid_super)
            .or_else(|| expression_invalid_super(target)),
        Statement::ClearScreen { console, .. }
        | Statement::Beep { console, .. }
        | Statement::Release { value: console, .. }
        | Statement::Stop { code: console, .. }
        | Statement::Call {
            expression: console,
            ..
        } => expression_invalid_super(console),
        Statement::Binding { initializer, .. } => {
            initializer.as_ref().and_then(expression_invalid_super)
        }
        Statement::Destructuring { source, .. } => expression_invalid_super(source),
        Statement::If {
            branches,
            otherwise,
            ..
        } => branches
            .iter()
            .find_map(|branch| {
                expression_invalid_super(&branch.condition).or_else(|| any(&branch.body.statements))
            })
            .or_else(|| otherwise.as_ref().and_then(|body| any(&body.statements))),
        Statement::While {
            condition, body, ..
        }
        | Statement::Repeat {
            condition, body, ..
        } => expression_invalid_super(condition).or_else(|| any(&body.statements)),
        Statement::For { body, .. }
        | Statement::MemberFunction {
            body: Some(body), ..
        } => any(&body.statements),
        _ => None,
    }
}

pub(crate) fn statement_block_uses_super(statements: &[Statement]) -> bool {
    statements.iter().any(statement_uses_super)
}

pub(crate) fn expression_uses_self(expression: &Expression) -> bool {
    crate::stack::guarded(|| expression_uses_self_unguarded(expression))
}

fn expression_uses_self_unguarded(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Name { name } => name == "SELF",
        ExpressionKind::Unary { operand, .. }
        | ExpressionKind::Cast { value: operand, .. }
        | ExpressionKind::Increment {
            target: operand, ..
        }
        | ExpressionKind::Length { operand }
        | ExpressionKind::SizeOf { operand } => expression_uses_self(operand),
        ExpressionKind::Binary { left, right, .. } => {
            expression_uses_self(left) || expression_uses_self(right)
        }
        ExpressionKind::Call { callee, arguments } => {
            expression_uses_self(callee) || arguments.iter().any(expression_uses_self)
        }
        ExpressionKind::AsyncCoreSubmit { target, arguments } => {
            expression_uses_self(target) || arguments.iter().any(expression_uses_self)
        }
        ExpressionKind::Await { handle, timeout } => {
            expression_uses_self(handle) || expression_uses_self(timeout)
        }
        ExpressionKind::Member { object, .. } => expression_uses_self(object),
        ExpressionKind::Index { object, index } => {
            expression_uses_self(object) || expression_uses_self(index)
        }
        ExpressionKind::Vector { values }
        | ExpressionKind::New {
            arguments: values, ..
        } => values.iter().any(expression_uses_self),
        _ => false,
    }
}

pub(crate) fn expression_uses_super(expression: &Expression) -> bool {
    crate::stack::guarded(|| expression_uses_super_unguarded(expression))
}

fn expression_uses_super_unguarded(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Super => true,
        ExpressionKind::Unary { operand, .. }
        | ExpressionKind::Cast { value: operand, .. }
        | ExpressionKind::Increment {
            target: operand, ..
        }
        | ExpressionKind::Length { operand }
        | ExpressionKind::SizeOf { operand } => expression_uses_super(operand),
        ExpressionKind::Binary { left, right, .. } => {
            expression_uses_super(left) || expression_uses_super(right)
        }
        ExpressionKind::Call { callee, arguments } => {
            expression_uses_super(callee) || arguments.iter().any(expression_uses_super)
        }
        ExpressionKind::AsyncCoreSubmit { target, arguments } => {
            expression_uses_super(target) || arguments.iter().any(expression_uses_super)
        }
        ExpressionKind::Await { handle, timeout } => {
            expression_uses_super(handle) || expression_uses_super(timeout)
        }
        ExpressionKind::Member { object, .. } => expression_uses_super(object),
        ExpressionKind::Index { object, index } => {
            expression_uses_super(object) || expression_uses_super(index)
        }
        ExpressionKind::Vector { values }
        | ExpressionKind::New {
            arguments: values, ..
        } => values.iter().any(expression_uses_super),
        _ => false,
    }
}

pub(crate) fn expression_invalid_super(expression: &Expression) -> Option<Span> {
    crate::stack::guarded(|| expression_invalid_super_unguarded(expression))
}

fn expression_invalid_super_unguarded(expression: &Expression) -> Option<Span> {
    let any = |values: &[Expression]| values.iter().find_map(expression_invalid_super);
    match &expression.kind {
        ExpressionKind::Super => Some(expression.span),
        ExpressionKind::Call { callee, arguments }
            if matches!(callee.kind, ExpressionKind::Super)
                || matches!(callee.kind, ExpressionKind::Member { ref object, .. } if matches!(object.kind, ExpressionKind::Super)) =>
        {
            any(arguments)
        }
        ExpressionKind::Call { callee, arguments } => {
            expression_invalid_super(callee).or_else(|| any(arguments))
        }
        ExpressionKind::AsyncCoreSubmit { target, arguments } => {
            expression_invalid_super(target).or_else(|| any(arguments))
        }
        ExpressionKind::Await { handle, timeout } => {
            expression_invalid_super(handle).or_else(|| expression_invalid_super(timeout))
        }
        ExpressionKind::Member { object, .. } => {
            if matches!(object.kind, ExpressionKind::Super) {
                Some(object.span)
            } else {
                expression_invalid_super(object)
            }
        }
        ExpressionKind::Unary { operand, .. }
        | ExpressionKind::Cast { value: operand, .. }
        | ExpressionKind::Increment {
            target: operand, ..
        }
        | ExpressionKind::Length { operand }
        | ExpressionKind::SizeOf { operand } => expression_invalid_super(operand),
        ExpressionKind::Binary { left, right, .. } => {
            expression_invalid_super(left).or_else(|| expression_invalid_super(right))
        }
        ExpressionKind::Index { object, index } => {
            expression_invalid_super(object).or_else(|| expression_invalid_super(index))
        }
        ExpressionKind::Vector { values }
        | ExpressionKind::New {
            arguments: values, ..
        } => any(values),
        _ => None,
    }
}
