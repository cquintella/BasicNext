#![allow(clippy::wildcard_imports)]
use super::*;
#[path = "lowering_callable.rs"]
mod lowering_callable;
use lowering_callable::*;

pub(crate) fn module_prefix(root: ModuleId, id: ModuleId) -> String {
    if id == root {
        String::new()
    } else {
        format!("#{}.", id.0)
    }
}

pub(crate) fn collect_methods(program: &Program, prefix: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &program.items {
        let Item::Declaration {
            kind,
            name,
            base_class,
            statements,
            ..
        } = item
        else {
            continue;
        };
        if matches!(kind, DeclarationKind::Class | DeclarationKind::Struct) {
            for statement in statements {
                if let Statement::Binding {
                    name: field,
                    type_ref,
                    is_static,
                    ..
                } = statement
                {
                    if *is_static {
                        names.insert(format!("{prefix}{name}.{field}.$static_field"));
                    } else {
                        names.insert(format!("{prefix}{name}.{field}.$field"));
                    }
                    if type_ref
                        .alternatives
                        .first()
                        .is_some_and(|atom| atom.name == "WEAK")
                    {
                        names.insert(format!("{prefix}{name}.{field}.$weak"));
                    }
                }
            }
        }
        match kind {
            DeclarationKind::Class => {
                for statement in statements {
                    if let Statement::MemberFunction { name: method, .. } = statement {
                        names.insert(format!("{prefix}{name}.{method}"));
                    }
                }
                names.insert(format!("{prefix}{name}.$init"));
                if statements.iter().any(static_initializer_runs_code) {
                    names.insert(format!("{prefix}{name}{INIT_RUNS_CODE}"));
                }
                names.insert(format!("{prefix}{name}.$fields"));
                names.insert(format!("{prefix}{name}.$release"));
                if base_class.is_some()
                    && !statements.iter().any(|statement| {
                        matches!(statement, Statement::MemberFunction { name, body: None, .. } if name == "CONSTRUCTOR")
                    })
                {
                    names.insert(format!("{prefix}{name}.CONSTRUCTOR"));
                }
            }
            DeclarationKind::Struct => {
                names.insert(format!("{prefix}{name}.$default"));
            }
            DeclarationKind::Function => {
                names.insert(format!("{prefix}{name}"));
            }
            // A value of an interface type holds an object.
            DeclarationKind::Interface => {
                names.insert(format!("{prefix}{name}.$interface"));
            }
        }
    }
    loop {
        let mut changed = false;
        for item in &program.items {
            let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                base_class: Some(base),
                ..
            } = item
            else {
                continue;
            };
            let Some(base) = base.alternatives.first() else {
                continue;
            };
            let base_destructor = class_method_name(prefix, &base.name, "DESTRUCTOR");
            if names.contains(&base_destructor) {
                changed |= names.insert(class_method_name(prefix, name, "DESTRUCTOR"));
            }
        }
        if !changed {
            break;
        }
    }
    names
}

pub(crate) fn collect_weak_statics(program: &Program, prefix: &str) -> BTreeSet<(String, String)> {
    let mut fields = BTreeSet::new();
    for item in &program.items {
        if let Item::Declaration {
            kind: DeclarationKind::Class,
            name,
            statements,
            ..
        } = item
        {
            for statement in statements {
                if let Statement::Binding {
                    name: field,
                    type_ref,
                    is_static: true,
                    ..
                } = statement
                    && type_ref
                        .alternatives
                        .first()
                        .is_some_and(|atom| atom.name == "WEAK")
                {
                    fields.insert((format!("{prefix}{name}"), field.clone()));
                }
            }
        }
    }
    fields
}

#[allow(clippy::too_many_lines)] // Class lowering keeps construction order explicit.
pub(crate) fn lower_program(
    program: &Program,
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    method_names: &MethodIndex,
) -> Result<Vec<Function>, Diagnostic> {
    let mut functions = Vec::new();
    for item in &program.items {
        let Item::Declaration {
            kind,
            name: type_name,
            statements,
            span,
            ..
        } = item
        else {
            continue;
        };
        match kind {
            DeclarationKind::Class => {
                let resolved_base = model.class_model.bases.get(type_name).cloned();
                if let Some(init) = lower_static_init(
                    model,
                    module_id,
                    prefix,
                    type_name,
                    statements,
                    *span,
                    method_names,
                )? {
                    functions.push(init);
                }
                functions.push(lower_instance_fields(
                    model,
                    module_id,
                    prefix,
                    type_name,
                    statements,
                    *span,
                    method_names,
                )?);
                functions.push(lower_field_release(
                    model,
                    module_id,
                    &ClassBody {
                        prefix,
                        name: type_name,
                        base: resolved_base.as_deref(),
                        statements,
                        span: *span,
                    },
                    method_names,
                )?);
                for statement in statements {
                    let Statement::MemberFunction {
                        name,
                        is_static,
                        parameters,
                        signature,
                        body: Some(body),
                        span,
                        ..
                    } = statement
                    else {
                        continue;
                    };
                    functions.push(lower_callable(
                        model,
                        module_id,
                        &format!("{prefix}{type_name}.{name}"),
                        match name.as_str() {
                            "CONSTRUCTOR" => FunctionKind::Constructor,
                            "DESTRUCTOR" => FunctionKind::Destructor,
                            _ => FunctionKind::User,
                        },
                        Some(format!("{prefix}{type_name}")),
                        false,
                        signature.as_ref(),
                        parameters,
                        &body.statements,
                        *span,
                        (!*is_static).then_some(body.span),
                        (name == "CONSTRUCTOR")
                            .then(|| resolved_base.clone())
                            .flatten()
                            .filter(|_| {
                                !body.statements.first().is_some_and(|statement| {
                                    matches!(statement, Statement::Call { expression, .. } if matches!(expression.kind, ExpressionKind::Call { ref callee, .. } if matches!(callee.kind, ExpressionKind::Super)))
                                })
                            }),
                        (name == "DESTRUCTOR")
                            .then(|| resolved_base.clone())
                            .flatten()
                            .filter(|base| method_names.contains(&class_method_name(prefix, base, "DESTRUCTOR"))),
                        method_names,
                        prefix,
                    )?);
                }
                if let Some(base) = resolved_base.as_deref()
                    && !statements.iter().any(|statement| {
                        matches!(statement, Statement::MemberFunction { name, .. } if name == "CONSTRUCTOR")
                    })
                {
                    functions.push(lower_inherited_constructor(
                        module_id,
                        prefix,
                        type_name,
                        base,
                        *span,
                        method_names,
                    )?);
                }
                if let Some(base) = resolved_base.as_deref()
                    && !statements.iter().any(|statement| {
                        matches!(statement, Statement::MemberFunction { name, .. } if name == "DESTRUCTOR")
                    })
                    && method_names.contains(&class_method_name(prefix, base, "DESTRUCTOR"))
                {
                    functions.push(lower_inherited_destructor(
                        module_id,
                        prefix,
                        type_name,
                        base,
                        *span,
                        method_names,
                    )?);
                }
            }
            DeclarationKind::Struct => {
                functions.push(lower_struct_default(
                    model,
                    module_id,
                    prefix,
                    type_name,
                    statements,
                    *span,
                    method_names,
                )?);
            }
            _ => {}
        }
    }
    let has_session_entry = program.items.iter().any(|item| {
        matches!(
            item,
            Item::Declaration {
                kind: DeclarationKind::Function,
                name,
                ..
            } if name == bn_ir::names::SESSION_ENTRY
        )
    });
    for item in &program.items {
        let Item::Declaration {
            kind: DeclarationKind::Function,
            name,
            signature: Some(signature),
            asynchronous,
            statements,
            span,
            ..
        } = item
        else {
            continue;
        };
        let is_entry = prefix.is_empty()
            && (name == bn_ir::names::SESSION_ENTRY
                || (!has_session_entry && name == bn_ir::names::ENTRY));
        functions.push(lower_callable(
            model,
            module_id,
            &format!("{prefix}{name}"),
            if is_entry {
                FunctionKind::Entry
            } else {
                FunctionKind::User
            },
            None,
            *asynchronous,
            Some(signature),
            &signature.parameters,
            statements,
            *span,
            None,
            None,
            None,
            method_names,
            prefix,
        )?);
    }
    Ok(functions)
}

pub(crate) fn lower_static_init(
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    class_name: &str,
    statements: &[Statement],
    span: Span,
    method_names: &MethodIndex,
) -> Result<Option<Function>, Diagnostic> {
    let statics: Vec<_> = statements
        .iter()
        .filter(|statement| {
            matches!(
                statement,
                Statement::Binding {
                    is_static: true,
                    ..
                }
            )
        })
        .collect();
    if statics.is_empty() {
        return Ok(None);
    }
    let mut builder = Builder::new(model, method_names, prefix, module_id);
    let class = format!("{prefix}{class_name}");
    for statement in statics {
        let Statement::Binding {
            name,
            initializer,
            type_ref,
            span,
            ..
        } = statement
        else {
            continue;
        };
        let ty = type_at(model, *span).unwrap_or_else(|_| named_or_void(type_ref));
        let mut value = if let Some(initializer) = initializer {
            builder.expression(initializer)?
        } else {
            builder.default_value(ty.clone(), type_ref, *span)?
        };
        // The initialized field owns its value (a weak field never does).
        if type_ref
            .alternatives
            .first()
            .is_none_or(|atom| atom.name != "WEAK")
        {
            value = builder.owned_value(value, *span);
        }
        builder.emit(Instruction::StoreStatic {
            previous: None,
            value,
            ty,
            span: *span,
            target: Box::new(bn_ir::StaticRef {
                class: class.clone(),
                field: name.clone(),
            }),
        });
        if !builder.terminated() {
            builder.release_temporaries(None);
        }
    }
    if !builder.terminated() {
        builder.terminate(Terminator::Return { value: None });
    }
    Ok(Some(Function {
        name: format!("{class}.$init"),
        kind: FunctionKind::Init,
        owner: Some(class.clone()),
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::new(),
        jumps: HashMap::new(),
        span,
    }))
}

const SYNTHETIC_SELF: SymbolId = {
    // $fields has no AST SELF binding; runtime maps this parameter to the instance.
    SymbolId::from_raw(u32::MAX)
};

/// The receiver parameter of a function generated for `class_name`.
fn synthetic_self(class_name: &str) -> bn_ir::Parameter {
    bn_ir::Parameter {
        symbol: SYNTHETIC_SELF,
        ty: Type::Named(class_name.into()),
    }
}

pub(crate) fn lower_instance_fields(
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    class_name: &str,
    statements: &[Statement],
    span: Span,
    method_names: &MethodIndex,
) -> Result<Function, Diagnostic> {
    let mut builder = Builder::new(model, method_names, prefix, module_id);
    builder.receiver = Some((SYNTHETIC_SELF, Type::Named(class_name.into())));
    let receiver = builder.load(SYNTHETIC_SELF, Type::Named(class_name.into()), span);
    emit_field_inits(
        &mut builder,
        model,
        statements,
        receiver,
        &qualified_class_name(prefix, class_name),
    )?;
    let waits = statements
        .iter()
        .any(|statement| is_constructor_field(model, statement));
    if !builder.terminated() {
        if !waits && model.destructor_classes.contains(class_name) {
            builder.mark_built(&qualified_class_name(prefix, class_name), receiver, span);
        }
        builder.terminate(Terminator::Return { value: None });
    }
    Ok(Function {
        name: format!("{prefix}{class_name}.$fields"),
        kind: FunctionKind::FieldInit,
        owner: Some(format!("{prefix}{class_name}")),
        asynchronous: false,
        parameters: vec![synthetic_self(class_name)],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::from([(SYNTHETIC_SELF, "SELF".into())]),
        jumps: HashMap::new(),
        span,
    })
}

/// `Class.$release` (`FunctionKind::ReleaseFields`, proposal
/// `arc-shared-core-0.6.5`, "Destruction sequence, generated once"): run by
/// ARC after the destructor chain, it releases the class's own strong fields
/// in reverse declaration order, then calls its base class's, so derived
/// fields go before base fields (0.7.md, "Zero strong → destructor").
/// The declaration of a class being lowered: its module prefix, name, base
/// class, member statements and span.
pub(crate) struct ClassBody<'a> {
    pub prefix: &'a str,
    pub name: &'a str,
    pub base: Option<&'a str>,
    pub statements: &'a [Statement],
    pub span: Span,
}

pub(crate) fn lower_field_release(
    model: &SemanticModel,
    module_id: FrontendModuleId,
    class: &ClassBody<'_>,
    method_names: &MethodIndex,
) -> Result<Function, Diagnostic> {
    let ClassBody {
        prefix,
        name: class_name,
        base: base_class,
        statements,
        span,
    } = *class;
    let owner = qualified_class_name(prefix, class_name);
    let self_type = Type::Named(class_name.into());
    let mut builder = Builder::new(model, method_names, prefix, module_id);
    builder.defer_release_checks();
    let receiver = builder.load(SYNTHETIC_SELF, self_type, span);
    for statement in statements.iter().rev() {
        let Statement::Binding {
            name,
            type_ref,
            is_static: false,
            span: field_span,
            ..
        } = statement
        else {
            continue;
        };
        let ty = type_at(model, *field_span).unwrap_or_else(|_| named_or_void(type_ref));
        let weak = type_ref
            .alternatives
            .first()
            .is_some_and(|atom| atom.name == "WEAK");
        if weak || !builder.is_arc(&ty) {
            continue;
        }
        let taken = builder.value();
        builder.emit(Instruction::TakeMember {
            destination: taken,
            object: receiver,
            ty,
            span: *field_span,
            member: Box::new(bn_ir::MemberRef {
                field: None,
                name: name.clone(),
                owner: owner.clone(),
            }),
        });
        builder.emit(Instruction::Release {
            value: taken,
            destructor: None,
            span: *field_span,
        });
    }
    if let Some(base) = base_class {
        let callee = builder.function_constant(
            &format!("@super:{}", class_method_name(prefix, base, "$release")),
            span,
        );
        let unused = builder.value();
        builder.emit(Instruction::Call {
            destination: unused,
            callee,
            arguments: vec![receiver],
            ty: Type::Named("VOID".into()),
            span,
        });
    }
    builder.terminate(Terminator::Return { value: None });
    Ok(Function {
        name: format!("{owner}.$release"),
        kind: FunctionKind::ReleaseFields,
        owner: Some(owner),
        asynchronous: false,
        parameters: vec![synthetic_self(class_name)],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::from([(SYNTHETIC_SELF, "SELF".into())]),
        jumps: HashMap::new(),
        span,
    })
}

pub(crate) fn lower_inherited_constructor(
    module_id: FrontendModuleId,
    prefix: &str,
    class_name: &str,
    base_class: &str,
    span: Span,
    methods: &MethodIndex,
) -> Result<Function, Diagnostic> {
    let empty_model = SemanticModel::default();
    let mut builder = Builder::new(&empty_model, methods, prefix, module_id);
    builder.derived_fields = Some(format!("{prefix}{class_name}.$fields"));
    let receiver = builder.load(SYNTHETIC_SELF, Type::Named(class_name.into()), span);
    builder.emit_super_construction(base_class, receiver, Vec::new(), span);
    builder.emit_derived_fields(receiver, span);
    builder.terminate(Terminator::Return { value: None });
    Ok(Function {
        name: format!("{prefix}{class_name}.CONSTRUCTOR"),
        kind: FunctionKind::Constructor,
        owner: Some(format!("{prefix}{class_name}")),
        asynchronous: false,
        parameters: vec![synthetic_self(class_name)],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::from([(SYNTHETIC_SELF, "SELF".into())]),
        jumps: HashMap::new(),
        span,
    })
}

pub(crate) fn lower_inherited_destructor(
    module_id: FrontendModuleId,
    prefix: &str,
    class_name: &str,
    base_class: &str,
    span: Span,
    methods: &MethodIndex,
) -> Result<Function, Diagnostic> {
    let empty_model = SemanticModel::default();
    let mut builder = Builder::new(&empty_model, methods, prefix, module_id);
    let receiver = builder.load(SYNTHETIC_SELF, Type::Named(class_name.into()), span);
    let callee = builder.function_constant(
        &format!(
            "@super:{}",
            class_method_name(prefix, base_class, "DESTRUCTOR")
        ),
        span,
    );
    let destination = builder.value();
    builder.emit(Instruction::Call {
        destination,
        callee,
        arguments: vec![receiver],
        ty: Type::Named("VOID".into()),
        span,
    });
    builder.terminate(Terminator::Return { value: None });
    Ok(Function {
        name: format!("{prefix}{class_name}.DESTRUCTOR"),
        kind: FunctionKind::Destructor,
        owner: Some(format!("{prefix}{class_name}")),
        asynchronous: false,
        parameters: vec![synthetic_self(class_name)],
        weak_symbols: HashSet::new(),
        return_type: Type::Named("VOID".into()),
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::from([(SYNTHETIC_SELF, "SELF".into())]),
        jumps: HashMap::new(),
        span,
    })
}

pub(crate) fn lower_struct_default(
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    struct_name: &str,
    statements: &[Statement],
    span: Span,
    method_names: &MethodIndex,
) -> Result<Function, Diagnostic> {
    let mut builder = Builder::new(model, method_names, prefix, module_id);
    let storage_ty = Type::Named(qualified_class_name(prefix, struct_name));
    let record = builder.value();
    builder.emit(Instruction::Default {
        destination: record,
        ty: storage_ty.clone(),
        dimensions: Vec::new().into(),
        dynamic_dimensions: Vec::new().into(),
        span,
    });
    emit_field_inits(
        &mut builder,
        model,
        statements,
        record,
        &qualified_class_name(prefix, struct_name),
    )?;
    if !builder.terminated() {
        builder.terminate(Terminator::Return {
            value: Some(record),
        });
    }
    Ok(Function {
        name: format!("{prefix}{struct_name}.$default"),
        kind: FunctionKind::Default,
        owner: Some(format!("{prefix}{struct_name}")),
        asynchronous: false,
        parameters: Vec::new(),
        weak_symbols: HashSet::new(),
        return_type: storage_ty,
        entry: BlockId(0),
        blocks: builder.finish()?,
        symbol_names: HashMap::new(),
        jumps: HashMap::new(),
        span,
    })
}

/// Whether `statement` declares a field the constructor gives its first value.
fn is_constructor_field(model: &SemanticModel, statement: &Statement) -> bool {
    matches!(statement, Statement::Binding { span, .. } if model.constructor_fields.contains(span))
}

pub(crate) fn emit_field_inits(
    builder: &mut Builder<'_>,
    model: &SemanticModel,
    statements: &[Statement],
    object: ValueId,
    owner: &str,
) -> Result<(), Diagnostic> {
    for statement in statements {
        if is_constructor_field(model, statement) {
            continue;
        }
        let Statement::Binding {
            name,
            initializer,
            type_ref,
            is_static: false,
            span,
            ..
        } = statement
        else {
            continue;
        };
        let ty = type_at(model, *span).unwrap_or_else(|_| named_or_void(type_ref));
        let mut value = if let Some(initializer) = initializer {
            builder.expression(initializer)?
        } else {
            builder.default_value(ty.clone(), type_ref, *span)?
        };
        // The initialized field owns its value (a weak field never does).
        if type_ref
            .alternatives
            .first()
            .is_none_or(|atom| atom.name != "WEAK")
        {
            value = builder.owned_value(value, *span);
        }
        builder.emit(Instruction::SetMember {
            previous: None,
            object,
            value,
            ty,
            span: *span,
            member: Box::new(bn_ir::MemberRef {
                field: None,
                name: name.clone(),
                owner: owner.into(),
            }),
        });
        if !builder.terminated() {
            builder.release_temporaries(Some(object));
        }
    }
    Ok(())
}

/// The data and `body`-bound functions of a standard module: the `STATIC`
/// field initializers of its classes (`Log.Level.INFO`), the default value of
/// its STRUCTs (`Log.Event`), and any members marked `body` in its `.binding`.
pub(crate) fn lower_standard_module_data(
    program: &Program,
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    method_names: &MethodIndex,
    binding: &bn_ir::binding::BindingTable,
    skip_static: bool,
) -> Result<Vec<Function>, Diagnostic> {
    let mut functions = Vec::new();
    for item in &program.items {
        let Item::Declaration {
            kind,
            name,
            signature,
            asynchronous,
            statements,
            span,
            ..
        } = item
        else {
            continue;
        };
        match kind {
            DeclarationKind::Class => {
                if !skip_static
                    && let Some(init) = lower_static_init(
                        model,
                        module_id,
                        prefix,
                        name,
                        statements,
                        *span,
                        method_names,
                    )?
                {
                    functions.push(init);
                }
                functions.push(lower_instance_fields(
                    model,
                    module_id,
                    prefix,
                    name,
                    statements,
                    *span,
                    method_names,
                )?);
                if binding.handle(name).is_none() {
                    functions.push(lower_field_release(
                        model,
                        module_id,
                        &ClassBody {
                            prefix,
                            name,
                            base: None,
                            statements,
                            span: *span,
                        },
                        method_names,
                    )?);
                }
                lower_standard_class_methods(
                    &mut functions,
                    model,
                    module_id,
                    prefix,
                    name,
                    statements,
                    method_names,
                    binding,
                )?;
            }
            DeclarationKind::Struct => functions.push(lower_struct_default(
                model,
                module_id,
                prefix,
                name,
                statements,
                *span,
                method_names,
            )?),
            DeclarationKind::Function => {
                if let Some(signature) = signature
                    && binding.member(name) == Some(&bn_ir::binding::MemberBinding::Body)
                {
                    functions.push(lower_callable(
                        model,
                        module_id,
                        &format!("{prefix}{name}"),
                        FunctionKind::User,
                        None,
                        *asynchronous,
                        Some(signature),
                        &signature.parameters,
                        statements,
                        *span,
                        None,
                        None,
                        None,
                        method_names,
                        prefix,
                    )?);
                }
            }
            DeclarationKind::Interface => {}
        }
    }
    Ok(functions)
}

#[allow(clippy::too_many_arguments)]
fn lower_standard_class_methods(
    functions: &mut Vec<Function>,
    model: &SemanticModel,
    module_id: FrontendModuleId,
    prefix: &str,
    name: &str,
    statements: &[Statement],
    method_names: &MethodIndex,
    binding: &bn_ir::binding::BindingTable,
) -> Result<(), Diagnostic> {
    for statement in statements {
        let Statement::MemberFunction {
            name: method,
            is_static,
            parameters,
            signature,
            body: Some(body),
            span,
            ..
        } = statement
        else {
            continue;
        };
        if binding.member(&format!("{name}.{method}")) != Some(&bn_ir::binding::MemberBinding::Body)
        {
            continue;
        }
        functions.push(lower_callable(
            model,
            module_id,
            &format!("{prefix}{name}.{method}"),
            match method.as_str() {
                "CONSTRUCTOR" => FunctionKind::Constructor,
                "DESTRUCTOR" => FunctionKind::Destructor,
                _ => FunctionKind::User,
            },
            Some(format!("{prefix}{name}")),
            false,
            signature.as_ref(),
            parameters,
            &body.statements,
            *span,
            (!*is_static).then_some(body.span),
            None,
            None,
            method_names,
            prefix,
        )?);
    }
    Ok(())
}

/// Marks, among the names of a class, that its `STATIC` initializers may run
/// code of the program, and so stop it.
pub(crate) const INIT_RUNS_CODE: &str = ".$init.$code";

/// Whether `statement` is a `STATIC` field whose value is more than an
/// expression over literals.
fn static_initializer_runs_code(statement: &Statement) -> bool {
    let Statement::Binding {
        is_static: true,
        initializer,
        type_ref,
        ..
    } = statement
    else {
        return false;
    };
    initializer.as_ref().map_or_else(
        // The default of a `STRUCT` runs the initializers of its fields.
        || {
            type_ref.alternatives.iter().any(|atom| {
                !is_numeric_type_name(&atom.name)
                    && !matches!(atom.name.as_str(), "STRING" | "BOOLEAN" | "NULL" | "NA")
            })
        },
        |value| !is_literal_value(value),
    )
}

fn is_literal_value(value: &Expression) -> bool {
    crate::stack::guarded(|| match &value.kind {
        ExpressionKind::Literal(_) => true,
        ExpressionKind::Unary { operand, .. } => is_literal_value(operand),
        ExpressionKind::Cast { value, .. } => is_literal_value(value),
        ExpressionKind::Binary { left, right, .. } => {
            is_literal_value(left) && is_literal_value(right)
        }
        ExpressionKind::Vector { values } => values.iter().all(is_literal_value),
        _ => false,
    })
}
