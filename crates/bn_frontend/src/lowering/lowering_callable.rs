#![allow(clippy::wildcard_imports)]
use super::*;
use crate::lowering::builder::construction::Building;

#[allow(clippy::too_many_arguments)] // Callable lowering keeps signature, body, and SELF explicit.
pub(crate) fn lower_callable(
    model: &SemanticModel,
    module_id: FrontendModuleId,
    name: &str,
    kind: FunctionKind,
    owner: Option<String>,
    asynchronous: bool,
    signature: Option<&FunctionSignature>,
    parameters: &[crate::ast::Parameter],
    statements: &[Statement],
    span: Span,
    self_span: Option<Span>,
    implicit_super: Option<String>,
    parent_destructor: Option<String>,
    methods: &MethodIndex,
    prefix: &str,
) -> Result<Function, Diagnostic> {
    let mut builder = Builder::new(model, methods, prefix, module_id);
    builder.in_destructor = kind == FunctionKind::Destructor;
    for parameter in parameters {
        let symbol = builder.symbol(parameter.span)?;
        builder.parameters.insert(symbol);
    }
    if kind == FunctionKind::Constructor {
        builder.building = owner
            .as_deref()
            .and_then(|owner| Building::of(model, prefix, owner));
        builder.derived_fields = Some(format!(
            "{}{}",
            name.trim_end_matches("CONSTRUCTOR"),
            "$fields"
        ));
    }
    if let Some(self_span) = self_span {
        let receiver = builder.symbol(self_span)?;
        // SELF is the receiver parameter: borrowed, as every parameter.
        builder.parameters.insert(receiver);
        builder.receiver = Some((receiver, type_at(model, self_span)?));
    }
    let explicit_super = statements.first().is_some_and(|statement| {
        matches!(statement, Statement::Call { expression, .. } if matches!(expression.kind, ExpressionKind::Call { ref callee, .. } if matches!(callee.kind, ExpressionKind::Super)))
    });
    if let Some(base) = implicit_super {
        let (receiver, receiver_type) = builder
            .receiver
            .clone()
            .ok_or_else(|| ir_error("implicit SUPER call has no receiver", span))?;
        let receiver = builder.load(receiver, receiver_type, span);
        builder.emit_super_construction(&base, receiver, Vec::new(), span);
        builder.emit_derived_fields(receiver, span);
    } else if name.ends_with(".CONSTRUCTOR")
        && !explicit_super
        && let Some((receiver, receiver_type)) = builder.receiver.clone()
    {
        let receiver = builder.load(receiver, receiver_type, span);
        builder.emit_derived_fields(receiver, span);
    }
    // The body is the function's outer scope: its ARC locals are released
    // when it ends (parameters and SELF are borrowed). The top-level bindings
    // of an interactive session's entry belong to the session, which keeps
    // them for later turns and releases them when it drops them
    // (ide-tooling.md, "Interactive sessions"); its inner blocks stay scoped.
    if name == bn_ir::names::SESSION_ENTRY {
        builder.own_outer_scope_by_session();
    }
    let skipped = match &owner {
        Some(owner) if kind == FunctionKind::Destructor => {
            Some(builder.skip_unless_built(owner, span)?)
        }
        _ => None,
    };
    builder.destructor_exit = skipped;
    builder.scoped_statements(statements)?;
    builder.destructor_exit = None;
    if let Some(skipped) = skipped {
        builder.jump_if_open(skipped);
        builder.current = skipped;
    }
    if let Some(base) = parent_destructor
        && !builder.terminated()
    {
        builder.emit_base_destructor(&base, span)?;
    }
    if !builder.terminated() {
        end_body(&mut builder, name, statements, span);
    }
    let mut declared = Vec::new();
    if let Some((receiver, ty)) = &builder.receiver {
        declared.push(bn_ir::Parameter {
            symbol: *receiver,
            ty: ty.clone(),
        });
    }
    for parameter in parameters {
        declared.push(bn_ir::Parameter {
            symbol: builder.symbol(parameter.span)?,
            ty: type_at(model, parameter.span)?,
        });
    }
    let return_type = if let Some(signature) = signature {
        type_at(model, signature.return_type.span)
            .unwrap_or_else(|_| named_or_void(&signature.return_type))
    } else {
        Type::Named("VOID".into())
    };
    let symbol_names = builder.take_symbol_names(&declared);
    let jumps = std::mem::take(&mut builder.jumps);
    Ok(Function {
        name: name.into(),
        kind,
        owner,
        asynchronous,
        parameters: declared,
        weak_symbols: collect_weak_symbols(model, statements),
        return_type,
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names,
        jumps,
        span,
    })
}

/// Ends a body that reaches its end: it returns, or it is a native member.
fn end_body(builder: &mut Builder<'_>, name: &str, statements: &[Statement], span: Span) {
    let native = name
        .strip_prefix(&*builder.prefix)
        .unwrap_or(name)
        .split_once('.')
        .is_some_and(|(class, member)| {
            super::is_native_member(builder.model, class, member, statements)
        });
    if !native {
        builder.terminate(Terminator::Return { value: None });
        return;
    }
    // No library serves it: every backend refuses the program before `Start`
    // (`Module::refuse_native_without_library`), so its body only has to be
    // well formed.
    let code = builder.constant(
        Constant::Integer("1".into()),
        Type::Integer(bn_types::IntegerType::Int32),
        span,
    );
    builder.terminate(Terminator::Stop { code });
}

fn collect_weak_symbols(model: &SemanticModel, statements: &[Statement]) -> HashSet<SymbolId> {
    fn collect(model: &SemanticModel, statements: &[Statement], output: &mut HashSet<SymbolId>) {
        crate::stack::guarded(|| collect_unguarded(model, statements, output));
    }

    fn collect_unguarded(
        model: &SemanticModel,
        statements: &[Statement],
        output: &mut HashSet<SymbolId>,
    ) {
        for statement in statements {
            match statement {
                Statement::Binding {
                    type_ref,
                    span,
                    additional_name_spans,
                    ..
                } if type_ref
                    .alternatives
                    .first()
                    .is_some_and(|atom| atom.name == "WEAK") =>
                {
                    for binding_span in
                        std::iter::once(*span).chain(additional_name_spans.iter().copied())
                    {
                        if let Some(symbol) = model.symbol_at(binding_span) {
                            output.insert(super::ir_symbol_id(symbol.id));
                        }
                    }
                }
                Statement::Destructuring { bindings, .. } => {
                    for binding in bindings {
                        let is_weak = binding.type_ref.as_ref().is_some_and(|type_ref| {
                            type_ref
                                .alternatives
                                .first()
                                .is_some_and(|atom| atom.name == "WEAK")
                        });
                        if is_weak && let Some(symbol) = model.symbol_at(binding.span) {
                            output.insert(super::ir_symbol_id(symbol.id));
                        }
                    }
                }
                Statement::If {
                    branches,
                    otherwise,
                    ..
                } => {
                    for branch in branches {
                        collect(model, &branch.body.statements, output);
                    }
                    if let Some(otherwise) = otherwise {
                        collect(model, &otherwise.statements, output);
                    }
                }
                Statement::While { body, .. }
                | Statement::Repeat { body, .. }
                | Statement::For { body, .. } => collect(model, &body.statements, output),
                _ => {}
            }
        }
    }

    let mut output = HashSet::new();
    collect(model, statements, &mut output);
    output
}
