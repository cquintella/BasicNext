//! Return checking: `RETURN` coverage and the statements that follow one.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

pub(crate) fn validate_returns(
    statements: &[Statement],
    return_type: &TypeReference,
    is_start: bool,
) -> Result<(), Diagnostic> {
    validate_return_statements(statements, return_type, is_start)?;
    let allows_empty = return_type
        .alternatives
        .iter()
        .any(|atom| atom.name == "VOID");
    if !allows_empty && !guarantees_return(statements) {
        return Err(error(
            DiagId::MISSING_RETURN,
            "non-VOID FUNCTION can complete without RETURN expression",
            return_type.span,
        ));
    }
    Ok(())
}

pub(crate) fn validate_return_statements(
    statements: &[Statement],
    return_type: &TypeReference,
    is_start: bool,
) -> Result<(), Diagnostic> {
    let is_void_only = return_type.alternatives.len() == 1
        && return_type
            .alternatives
            .first()
            .is_some_and(|atom| atom.name == "VOID");
    for statement in statements {
        match statement {
            Statement::Return {
                value: Some(value), ..
            } if is_start
                && integer_literal(value).is_some_and(|code| !(0..=255).contains(&code)) =>
            {
                return Err(error(
                    DiagId::INVALID_EXIT_CODE,
                    "Start return code must be in 0..255",
                    value.span,
                ));
            }
            Statement::Return { value, span } if is_void_only && value.is_some() => {
                return Err(type_mismatch(
                    "VOID return",
                    "value",
                    "VOID FUNCTION return",
                    *span,
                ));
            }
            Statement::Return { value: None, span }
                if !return_type
                    .alternatives
                    .iter()
                    .any(|atom| atom.name == "VOID") =>
            {
                return Err(type_mismatch(
                    "return value",
                    "no value",
                    "non-VOID FUNCTION return",
                    *span,
                ));
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => {
                for branch in branches {
                    validate_return_statements(&branch.body.statements, return_type, is_start)?;
                }
                if let Some(otherwise) = otherwise {
                    validate_return_statements(&otherwise.statements, return_type, is_start)?;
                }
            }
            Statement::While { body, .. }
            | Statement::Repeat { body, .. }
            | Statement::For { body, .. } => {
                validate_return_statements(&body.statements, return_type, is_start)?;
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn guarantees_return(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        Statement::Return { .. } | Statement::Stop { .. } => true,
        Statement::If {
            branches,
            otherwise: Some(otherwise),
            ..
        } => {
            branches
                .iter()
                .all(|branch| guarantees_return(&branch.body.statements))
                && guarantees_return(&otherwise.statements)
        }
        _ => false,
    })
}

pub(crate) fn statement_span(statement: &Statement) -> Span {
    match statement {
        Statement::If { span, .. }
        | Statement::While { span, .. }
        | Statement::Repeat { span, .. }
        | Statement::For { span, .. }
        | Statement::Binding { span, .. }
        | Statement::Destructuring { span, .. }
        | Statement::Assignment { span, .. }
        | Statement::Return { span, .. }
        | Statement::Print { span, .. }
        | Statement::Input { span, .. }
        | Statement::ClearScreen { span, .. }
        | Statement::Beep { span, .. }
        | Statement::Release { span, .. }
        | Statement::Stop { span, .. }
        | Statement::Control { span, .. }
        | Statement::Call { span, .. }
        | Statement::MemberFunction { span, .. } => *span,
    }
}
