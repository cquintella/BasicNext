#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn member_target(object: &Type, name: &str) -> Option<MemberTarget> {
    crate::stack::guarded(|| member_target_unguarded(object, name))
}

fn member_target_unguarded(object: &Type, name: &str) -> Option<MemberTarget> {
    let host_capability = match object {
        Type::HostClock => Some(crate::host_spec::Capability::Clock),
        Type::HostRandom => Some(crate::host_spec::Capability::Random),
        Type::HostFileSystem => Some(crate::host_spec::Capability::FileSystem),
        Type::HostNet => Some(crate::host_spec::Capability::Net),
        Type::HostExec => Some(crate::host_spec::Capability::Exec),
        Type::HostEnv => Some(crate::host_spec::Capability::Env),
        Type::HostConfig => Some(crate::host_spec::Capability::Config),
        Type::HostConsole => Some(crate::host_spec::Capability::Console),
        _ => None,
    };
    if let Some(capability) = host_capability {
        return Some(MemberTarget {
            module: None,
            owner: Some(capability.owner().into()),
            name: name.into(),
        });
    }
    match object {
        Type::Module(module) => Some(MemberTarget {
            module: Some(*module),
            owner: None,
            name: name.into(),
        }),
        Type::Named(owner) | Type::TypeName(owner) => Some(MemberTarget {
            module: None,
            owner: Some(owner.clone()),
            name: name.into(),
        }),
        Type::ImportedNamed {
            module,
            name: owner,
        }
        | Type::ImportedTypeName {
            module,
            name: owner,
        } => Some(MemberTarget {
            module: Some(*module),
            owner: Some(owner.clone()),
            name: name.into(),
        }),
        Type::Alternative(types) => {
            let mut targets = types.iter().filter_map(|ty| member_target(ty, name));
            let target = targets.next()?;
            targets.all(|other| other == target).then_some(target)
        }
        _ => None,
    }
}
pub(crate) fn constructor_target(ty: &Type) -> Option<MemberTarget> {
    match ty {
        Type::Named(owner) => Some(MemberTarget {
            module: None,
            owner: Some(owner.clone()),
            name: "CONSTRUCTOR".into(),
        }),
        Type::ImportedNamed {
            module,
            name: owner,
        } => Some(MemberTarget {
            module: Some(*module),
            owner: Some(owner.clone()),
            name: "CONSTRUCTOR".into(),
        }),
        Type::Pointer { .. } => Some(MemberTarget {
            module: None,
            owner: None,
            name: "NEW".into(),
        }),
        _ => None,
    }
}
pub(crate) fn validate_type_reference(reference: &TypeReference) -> Result<(), Diagnostic> {
    let mut types = Vec::new();
    for alternative in &reference.alternatives {
        if alternative.name == "POINTER" && !valid_pointer_parts(&alternative.parts) {
            return Err(error(
                DiagId::INVALID_POINTER_TYPE,
                "POINTER must name a numeric or declared element type, optionally followed by [literal] or []",
                alternative.span,
            ));
        }
        if alternative.name == "SYSTEM" {
            return Err(name_not_found(
                "SYSTEM",
                "Basic Next 0.6 (withdrawn in 0.2; use HOST.Args)",
                alternative.span,
            ));
        }
        let ty = type_from_atom(alternative);
        if types.contains(&ty) {
            return Err(type_mismatch(
                "unique alternative type",
                display(&ty),
                "alternative declaration",
                alternative.span,
            ));
        }
        types.push(ty);
    }
    Ok(())
}

pub(crate) fn valid_pointer_parts(parts: &[String]) -> bool {
    if parts.len() < 2 || parts[0] != "TO" {
        return false;
    }
    let shape = parts
        .iter()
        .position(|part| part == "LeftBracket")
        .unwrap_or(parts.len());
    let element = pointer_element_type(&parts[..shape]);
    if !matches!(element, Type::Integer(_) | Type::Float(_) | Type::Named(_)) {
        return false;
    }
    match &parts[shape..] {
        [] => true,
        [open, close] => open == "LeftBracket" && close == "RightBracket",
        [open, length, close] => {
            open == "LeftBracket" && parse_integer(length).is_some() && close == "RightBracket"
        }
        _ => false,
    }
}
/// `NAME_NOT_FOUND` with its facts: the name, and where it was looked up.
pub(crate) fn name_not_found(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), DiagnosticValue::Text(name.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
}

/// A diagnostic whose identity takes one free-text fact (`LEGACY_MESSAGE`
/// or `DETAIL`); identities with typed facts have their own constructor.
pub(crate) fn error(id: DiagId, message: impl Into<String>, span: Span) -> Diagnostic {
    let argument_name = match id.argument_schema() {
        [only] => only.name,
        schema => unreachable!(
            "{} needs an explicit argument mapping ({} arguments)",
            id.code(),
            schema.len()
        ),
    };
    Diagnostic::structured(
        id,
        vec![(argument_name.into(), DiagnosticValue::Text(message.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("single-argument schema for registered diagnostics")
}

/// `TYPE_MISMATCH` for a value of type `actual` where `expected` is required.
/// An integer literal out of the range of an integer type names its value
/// and the range; "INT32, but found INT32" said neither.
pub(crate) fn value_mismatch(
    expected: &Type,
    actual: &Type,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    if let (Type::Integer(kind), Type::IntegerLiteral(value)) = (expected, actual) {
        return integer_out_of_range(*kind, value, context, span);
    }
    type_mismatch(display(expected), display(actual), context, span)
}

/// `TYPE_MISMATCH` for the integer literal `value` outside `kind`.
pub(crate) fn integer_out_of_range(
    kind: IntegerType,
    value: &str,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    let (minimum, maximum) = integer_range(kind);
    let decimal = parse_integer(value).map_or_else(|| value.to_owned(), |value| value.to_string());
    let range = bn_catalog::fill(
        "frontend",
        "msg.numeric_type_range",
        &[
            ("type", &crate::types::integer_type_name(kind)),
            ("minimum", &minimum),
            ("maximum", &maximum),
        ],
    );
    type_mismatch(range, decimal, context, span)
}

pub(crate) fn type_mismatch(
    expected: impl Into<String>,
    actual: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::TYPE_MISMATCH,
        vec![
            ("expected".into(), DiagnosticValue::Text(expected.into())),
            ("actual".into(), DiagnosticValue::Text(actual.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("type-mismatch diagnostic schema")
}

pub(crate) fn unreachable_code(context: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        DiagId::UNREACHABLE_CODE,
        vec![("context".into(), DiagnosticValue::Text(context.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("unreachable-code diagnostic schema")
}

pub(crate) fn duplicate_name(name: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::structured(
        DiagId::DUPLICATE_NAME,
        vec![("name".into(), DiagnosticValue::Text(name.into()))],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("duplicate-name diagnostic schema")
}

pub(crate) fn undefined_name(
    name: impl Into<String>,
    context: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::structured(
        DiagId::NAME_NOT_FOUND,
        vec![
            ("name".into(), DiagnosticValue::Text(name.into())),
            ("context".into(), DiagnosticValue::Text(context.into())),
        ],
        vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("name-not-found diagnostic schema")
}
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
pub(crate) fn validate_member_names(statements: &[Statement]) -> Result<(), Diagnostic> {
    let mut names = std::collections::HashSet::new();
    for statement in statements {
        let (name, span) = match statement {
            Statement::Binding { name, span, .. }
            | Statement::MemberFunction { name, span, .. } => (name, *span),
            _ => continue,
        };
        if !names.insert(name) {
            return Err(duplicate_name(name, span));
        }
    }
    Ok(())
}
pub(crate) fn written_bindings(statements: &[Statement]) -> HashSet<String> {
    crate::stack::guarded(|| written_bindings_unguarded(statements))
}

/// The local bindings a block writes at any depth: the name target of an
/// assignment or of an `INPUT`. A narrowing of one of them cannot outlive
/// the block, nor survive into the next iteration of a loop body (0.6.md,
/// "`IS` narrowing").
fn written_bindings_unguarded(statements: &[Statement]) -> HashSet<String> {
    let mut written = HashSet::new();
    collect_written_bindings(statements, &mut written);
    written
}

fn collect_written_bindings(statements: &[Statement], written: &mut HashSet<String>) {
    crate::stack::guarded(|| collect_written_bindings_unguarded(statements, written));
}

fn collect_written_bindings_unguarded(statements: &[Statement], written: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Statement::Assignment { target, .. } | Statement::Input { target, .. } => {
                if let ExpressionKind::Name { name } = &target.kind {
                    written.insert(name.clone());
                }
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => {
                for branch in branches {
                    collect_written_bindings(&branch.body.statements, written);
                }
                if let Some(block) = otherwise {
                    collect_written_bindings(&block.statements, written);
                }
            }
            Statement::While { body, .. }
            | Statement::Repeat { body, .. }
            | Statement::For { body, .. } => collect_written_bindings(&body.statements, written),
            _ => {}
        }
    }
}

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
pub(crate) fn statement_has_invalid_super(statement: &Statement) -> bool {
    match statement {
        Statement::Assignment { target, value, .. } => {
            expression_has_invalid_super(target) || expression_has_invalid_super(value)
        }
        Statement::Return { value, .. } => value.as_ref().is_some_and(expression_has_invalid_super),
        Statement::Print { values, .. } => values.iter().any(expression_has_invalid_super),
        Statement::Input { prompt, target, .. } => {
            prompt.as_deref().is_some_and(expression_has_invalid_super)
                || expression_has_invalid_super(target)
        }
        Statement::ClearScreen { console, .. }
        | Statement::Beep { console, .. }
        | Statement::Release { value: console, .. }
        | Statement::Stop { code: console, .. }
        | Statement::Call {
            expression: console,
            ..
        } => expression_has_invalid_super(console),
        Statement::Binding { initializer, .. } => initializer
            .as_ref()
            .is_some_and(expression_has_invalid_super),
        Statement::Destructuring { source, .. } => expression_has_invalid_super(source),
        Statement::If {
            branches,
            otherwise,
            ..
        } => {
            branches.iter().any(|branch| {
                expression_has_invalid_super(&branch.condition)
                    || branch
                        .body
                        .statements
                        .iter()
                        .any(statement_has_invalid_super)
            }) || otherwise
                .as_ref()
                .is_some_and(|body| body.statements.iter().any(statement_has_invalid_super))
        }
        Statement::While {
            condition, body, ..
        }
        | Statement::Repeat {
            condition, body, ..
        } => {
            expression_has_invalid_super(condition)
                || body.statements.iter().any(statement_has_invalid_super)
        }
        Statement::For { body, .. }
        | Statement::MemberFunction {
            body: Some(body), ..
        } => body.statements.iter().any(statement_has_invalid_super),
        _ => false,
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
