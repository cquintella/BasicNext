#![allow(clippy::wildcard_imports)]
use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze_with_modules(
    program: &Program,
    module_exports: HashMap<ModuleId, HashMap<String, Type>>,
    module_imports: HashMap<String, ModuleId>,
    imported_types: HashMap<(ModuleId, String), ImportedTypeInfo>,
    module_constants: HashMap<(ModuleId, String), ConstantValue>,
    standard_modules: HashSet<ModuleId>,
    executable_module: bool,
    allow_variable_vectors: bool,
) -> Result<SemanticModel, Diagnostic> {
    Ok(analyze_with_modules_mode(
        program,
        Arc::new(module_exports),
        module_imports,
        HashMap::new(),
        Arc::new(imported_types),
        Arc::new(module_constants),
        standard_modules,
        HashMap::new(),
        Arc::default(),
        Arc::default(),
        executable_module,
        allow_variable_vectors,
        false,
        false,
    )?
    .model)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze_with_modules_collecting(
    program: &Program,
    module_exports: HashMap<ModuleId, HashMap<String, Type>>,
    module_imports: HashMap<String, ModuleId>,
    imported_types: HashMap<(ModuleId, String), ImportedTypeInfo>,
    module_constants: HashMap<(ModuleId, String), ConstantValue>,
    standard_modules: HashSet<ModuleId>,
    executable_module: bool,
    allow_variable_vectors: bool,
) -> Result<SemanticAnalysis, Diagnostic> {
    analyze_with_modules_mode(
        program,
        Arc::new(module_exports),
        module_imports,
        HashMap::new(),
        Arc::new(imported_types),
        Arc::new(module_constants),
        standard_modules,
        HashMap::new(),
        Arc::default(),
        Arc::default(),
        executable_module,
        allow_variable_vectors,
        false,
        true,
    )
}

#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub(crate) fn analyze_with_modules_mode(
    program: &Program,
    module_exports: Arc<HashMap<ModuleId, HashMap<String, Type>>>,
    module_imports: HashMap<String, ModuleId>,
    export_selectors: HashMap<String, String>,
    imported_types: Arc<HashMap<(ModuleId, String), ImportedTypeInfo>>,
    module_constants: Arc<HashMap<(ModuleId, String), ConstantValue>>,
    standard_modules: HashSet<ModuleId>,
    library_capabilities: HashMap<String, Vec<String>>,
    typed_members: Arc<HashMap<ModuleId, HashMap<String, usize>>>,
    native_members: Arc<HashMap<ModuleId, HashSet<String>>>,
    executable_module: bool,
    allow_variable_vectors: bool,
    is_standard_module: bool,
    collect_warnings: bool,
) -> Result<SemanticAnalysis, Diagnostic> {
    let mut analyzer = Analyzer {
        globals: HashMap::new(),
        members: HashMap::new(),
        member_overloads: HashMap::new(),
        module_exports,
        module_imports,
        export_selectors,
        typed_members,
        native_members,
        typed_calls: HashMap::new(),
        current_class: None,
        declaration_kinds: HashMap::new(),
        constructors: HashMap::new(),
        class_model: ClassModel::new(),
        native_handle_classes: HashSet::new(),
        declared_members: HashMap::new(),
        imported_types,
        standard_modules,
        is_standard_module,
        next_symbol: 0,
        next_type: 0,
        symbols: Vec::new(),
        expressions: Vec::new(),
        expression_index: HashMap::new(),
        return_types: HashMap::new(),
        layouts: HashMap::new(),
        executable_module,
        in_start: false,
        allow_variable_vectors,
        collect_warnings,
        warnings: Vec::new(),
        type_alias_uses: std::cell::RefCell::default(),
        host_aliases: HashMap::new(),
        struct_fields: HashMap::new(),
        layout_active: Vec::new(),
        recursive_struct: None,
        destructured_fields: Vec::new(),
        usable_names: HashSet::new(),
        tested_names: HashMap::new(),
        constructor_fields: HashSet::new(),
        completing_targets: HashSet::new(),
        waiting_classes: HashSet::new(),
    };
    analyzer.declare_imported_interfaces();
    analyzer.declare_globals(program)?;
    validate_implemented_interfaces(
        program,
        &analyzer.imported_types,
        &analyzer.module_imports,
        &analyzer.members,
    )?;
    analyzer.analyze_declarations(program)?;
    let type_alias_uses = analyzer.type_alias_uses.take();
    let model = SemanticModel {
        symbols: analyzer.symbols,
        expressions: analyzer.expressions,
        expression_index: analyzer.expression_index,
        return_types: analyzer.return_types,
        layouts: analyzer.layouts,
        class_model: analyzer.class_model,
        native_handle_classes: analyzer.native_handle_classes,
        counted_library_classes: HashSet::new(),
        library_capabilities,
        standard_modules: analyzer.standard_modules,
        module_constants,
        record_members: collect_record_members(&analyzer.members),
        struct_fields: {
            let mut fields = analyzer.struct_fields;
            #[expect(
                clippy::iter_over_hash_type,
                reason = "each imported STRUCT inserts its own key: the order changes nothing"
            )]
            for ((module, name), info) in analyzer.imported_types.iter() {
                if info.kind == DeclarationKind::Struct {
                    fields.insert(format!("#{}.{}", module.0, name), info.field_order.clone());
                }
            }
            fields
        },
        host_aliases: analyzer.host_aliases,
        destructured_fields: analyzer.destructured_fields,
        tested_names: analyzer
            .tested_names
            .into_values()
            .map(|symbol| symbol.id)
            .collect(),
        typed_calls: analyzer.typed_calls,
        constructor_fields: analyzer.constructor_fields,
        completing_targets: analyzer.completing_targets,
        waiting_classes: analyzer.waiting_classes,
        destructor_classes: field_initialization::classes_with_destructor(program),
    };
    let mut warnings = analyzer.warnings;
    if collect_warnings {
        warnings.extend(unused_binding_warnings(program, &model));
        warnings.extend(unused_import_warnings(program, &model, &type_alias_uses));
    }
    Ok(SemanticAnalysis { model, warnings })
}

fn collect_record_members(
    all_members: &HashMap<String, HashMap<String, Member>>,
) -> HashMap<String, Vec<RecordMember>> {
    all_members
        .iter()
        .map(|(owner, members)| {
            let mut fields = members
                .iter()
                .filter(|(_, member)| {
                    !member.is_static && !matches!(member.ty, Type::Function { .. })
                })
                .map(|(name, member)| RecordMember {
                    name: name.clone(),
                    ty: member.ty.clone(),
                    span: member.span,
                })
                .collect::<Vec<_>>();
            fields.sort_by(|left, right| left.name.cmp(&right.name));
            (owner.clone(), fields)
        })
        .collect()
}

fn unused_import_warnings(
    program: &Program,
    model: &SemanticModel,
    type_alias_uses: &HashSet<String>,
) -> Vec<Diagnostic> {
    let used_symbols = model
        .expressions
        .iter()
        .filter_map(|expression| expression.symbol_id)
        .collect::<HashSet<_>>();
    // The capabilities the imported libraries write through (`uses`).
    let library_uses = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Import { path, .. } if path.len() == 1 => {
                model.library_capabilities.get(&path[0])
            }
            _ => None,
        })
        .flatten()
        .collect::<HashSet<_>>();
    program
        .items
        .iter()
        .filter_map(|item| {
            let Item::Import {
                exported,
                path,
                alias,
                span,
            } = item
            else {
                return None;
            };
            let grants_capability = grants_library_capability(path, &library_uses);
            if *exported || type_alias_uses.contains(alias) || grants_capability {
                return None;
            }
            let symbol = model
                .symbols
                .iter()
                .find(|symbol| symbol.name == *alias && symbol.span == *span)?;
            (!used_symbols.contains(&symbol.id)).then(|| {
                Diagnostic::structured(
                    DiagId::UNUSED_IMPORT,
                    vec![("module".into(), DiagnosticValue::Text(alias.clone()))],
                    vec![Label {
                        span: *span,
                        style: LabelStyle::Primary,
                        text: None,
                    }],
                )
                .expect("unused import diagnostic schema")
            })
        })
        .collect()
}

/// An imported library writes through the `HOST` capabilities its binding
/// descriptor names (`uses`), and a program imports every capability it
/// uses directly: such an import is used even with no member access, and
/// removing it would break the program.
fn grants_library_capability(path: &[String], library_uses: &HashSet<&String>) -> bool {
    matches!(path, [host, capability] if host == bn_catalog::text("frontend", "msg.host_3")
        && library_uses.contains(capability))
}

fn unused_binding_warnings(program: &Program, model: &SemanticModel) -> Vec<Diagnostic> {
    let used_symbols = model
        .expressions
        .iter()
        .filter_map(|expression| expression.symbol_id)
        .collect::<HashSet<_>>();
    let used_members = model
        .expressions
        .iter()
        .filter_map(|expression| expression.member_target.as_ref())
        .chain(&model.destructured_fields)
        .filter_map(|target| Some((target.owner.as_deref()?, target.name.as_str())))
        .collect::<HashSet<_>>();
    let mut candidates = Vec::new();
    for item in &program.items {
        match item {
            Item::Constant { .. } | Item::Import { .. } => {}
            Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                statements,
                ..
            } => class_binding_candidates(name, statements, &mut candidates),
            // A STRUCT field is a member read through a value (`r.name`), never a
            // local; every field is public, so an exported STRUCT's fields may be
            // read by another module.
            Item::Declaration {
                kind: DeclarationKind::Struct,
                name,
                exported,
                statements,
                ..
            } => {
                if !*exported {
                    class_binding_candidates(name, statements, &mut candidates);
                }
            }
            Item::Declaration { statements, .. } => {
                binding_candidates(statements, &mut candidates);
            }
        }
    }
    candidates.extend(
        model
            .symbols
            .iter()
            .filter(|symbol| model.tested_names.contains(&symbol.id))
            .map(|symbol| BindingCandidate {
                name: symbol.name.clone(),
                span: symbol.span,
                member_owner: None,
            }),
    );
    candidates
        .into_iter()
        .filter_map(|candidate| {
            let BindingCandidate {
                name,
                span,
                member_owner,
            } = candidate;
            let symbol = model
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.span == span)?;
            let member_used = member_owner.as_deref().is_some_and(|owner| {
                used_members.iter().any(|(used_owner, used_name)| {
                    *used_name == name
                        && (*used_owner == owner || used_owner.rsplit('.').next() == Some(owner))
                })
            });
            (!used_symbols.contains(&symbol.id) && !member_used).then(|| {
                Diagnostic::structured(
                    DiagId::UNUSED_BINDING,
                    vec![("name".into(), DiagnosticValue::Text(name.clone()))],
                    vec![Label {
                        span,
                        style: LabelStyle::Primary,
                        text: None,
                    }],
                )
                .expect("unused binding diagnostic schema")
            })
        })
        .collect()
}

struct BindingCandidate {
    name: String,
    span: Span,
    member_owner: Option<String>,
}

fn class_binding_candidates(
    owner: &str,
    statements: &[Statement],
    candidates: &mut Vec<BindingCandidate>,
) {
    for statement in statements {
        match statement {
            Statement::Binding {
                name,
                additional_names,
                additional_name_spans,
                visibility,
                span,
                ..
            } if !matches!(
                *visibility,
                Some(crate::ast::Visibility::Public | crate::ast::Visibility::Protected)
            ) =>
            {
                candidates.push(BindingCandidate {
                    name: name.clone(),
                    span: *span,
                    member_owner: Some(owner.to_string()),
                });
                candidates.extend(additional_names.iter().enumerate().map(|(index, name)| {
                    BindingCandidate {
                        name: name.clone(),
                        span: additional_name_spans.get(index).copied().unwrap_or(*span),
                        member_owner: Some(owner.to_string()),
                    }
                }));
            }
            Statement::Binding { .. } => {}
            Statement::MemberFunction {
                body: Some(body), ..
            } => binding_candidates(&body.statements, candidates),
            _ => binding_candidates(std::slice::from_ref(statement), candidates),
        }
    }
}

fn binding_candidates(statements: &[Statement], candidates: &mut Vec<BindingCandidate>) {
    for statement in statements {
        match statement {
            Statement::Binding {
                name,
                additional_names,
                additional_name_spans,
                span,
                ..
            } => {
                candidates.push(BindingCandidate {
                    name: name.clone(),
                    span: *span,
                    member_owner: None,
                });
                candidates.extend(additional_names.iter().enumerate().map(|(index, name)| {
                    BindingCandidate {
                        name: name.clone(),
                        span: additional_name_spans.get(index).copied().unwrap_or(*span),
                        member_owner: None,
                    }
                }));
            }
            Statement::If {
                branches,
                otherwise,
                ..
            } => {
                for branch in branches {
                    binding_candidates(&branch.body.statements, candidates);
                }
                if let Some(otherwise) = otherwise {
                    binding_candidates(&otherwise.statements, candidates);
                }
            }
            Statement::While { body, .. }
            | Statement::Repeat { body, .. }
            | Statement::For { body, .. }
            | Statement::MemberFunction {
                body: Some(body), ..
            } => binding_candidates(&body.statements, candidates),
            _ => {}
        }
    }
}

pub(crate) fn exported_declarations(
    module: &crate::module_graph::LoadedModule,
    known: &HashMap<ModuleId, HashMap<String, Type>>,
) -> HashMap<String, Type> {
    let program = &module.program;
    let mut exports = HashMap::new();
    let imports = module_imports(module);
    let selectors = export_selectors(module);
    for item in &program.items {
        if let Item::Import {
            exported: true,
            path,
            alias,
            ..
        } = item
        {
            if path
                .first()
                .is_some_and(|part| part == bn_catalog::text("frontend", "msg.host_3"))
            {
                continue;
            }
            let Some(imported) = imports.get(alias) else {
                continue;
            };
            let ty = if let Some(name) = selectors.get(alias) {
                let Some(ty) = known.get(imported).and_then(|exports| exports.get(name)) else {
                    continue;
                };
                ty.clone()
            } else {
                Type::Module(*imported)
            };
            exports.insert(alias.clone(), ty);
            continue;
        }
        if let Item::Constant {
            exported: true,
            name,
            type_ref,
            ..
        } = item
        {
            exports.insert(
                name.clone(),
                qualify_local_type(module, type_from_reference(type_ref)),
            );
            continue;
        }
        let Item::Declaration {
            exported: true,
            name,
            kind,
            signature,
            statements,
            ..
        } = item
        else {
            continue;
        };
        let ty = signature
            .as_ref()
            .map_or_else(|| declaration_type(*kind, name), function_type);
        exports.insert(name.clone(), qualify_local_type(module, ty));
        if *kind == DeclarationKind::Class {
            for statement in statements {
                let Statement::Binding {
                    name: field,
                    type_ref,
                    is_static: true,
                    visibility,
                    ..
                } = statement
                else {
                    continue;
                };
                if *visibility != Some(crate::ast::Visibility::Public) {
                    continue;
                }
                exports.insert(
                    field.clone(),
                    qualify_local_type(module, type_from_reference(type_ref)),
                );
            }
        }
    }
    exports
}

pub(crate) fn exported_constants(
    graph: &ModuleGraph,
) -> HashMap<(ModuleId, String), ConstantValue> {
    let mut constants = HashMap::new();
    for module in &graph.modules {
        for item in &module.program.items {
            let Item::Constant {
                name, initializer, ..
            } = item
            else {
                continue;
            };
            let ExpressionKind::Literal(literal) = &initializer.kind else {
                continue;
            };
            let value = match literal {
                Literal::Integer(value) => ConstantValue::Integer(value.clone()),
                Literal::Float(value) | Literal::Special(value) => {
                    ConstantValue::Float(value.clone())
                }
                Literal::String(value) => ConstantValue::String(value.clone()),
                Literal::Boolean(value) => ConstantValue::Boolean(*value),
                Literal::Null => ConstantValue::Null,
                Literal::NotAvailable => ConstantValue::NotAvailable,
                Literal::EndOfFile => ConstantValue::EndOfFile,
                Literal::TypeName(_) => continue,
            };
            constants.insert((module.id, name.clone()), value);
        }
    }
    constants
}

#[allow(clippy::too_many_lines)] // Imported type catalogs preserve declaration shape explicitly.
pub(crate) fn imported_type_catalog(
    graph: &ModuleGraph,
) -> HashMap<(ModuleId, String), ImportedTypeInfo> {
    let mut catalog = HashMap::new();
    for module in &graph.modules {
        let aliases = module_imports(module);
        let native_handle_aliases = module
            .program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Import { path, alias, .. }
                    if path.len() == 2
                        && path[0] == bn_catalog::text("frontend", "msg.host_3")
                        && path[1] == "NativeHandle" =>
                {
                    Some(alias.as_str())
                }
                _ => None,
            })
            .collect::<HashSet<_>>();
        for item in &module.program.items {
            let Item::Declaration {
                exported: true,
                kind,
                name,
                base_class,
                interfaces,
                statements,
                ..
            } = item
            else {
                continue;
            };
            if *kind == DeclarationKind::Function {
                continue;
            }
            let is_native_handle = *kind == DeclarationKind::Class
                && base_class.as_ref().is_some_and(|base| {
                    base.alternatives.len() == 1 && {
                        let base_name = qualified_type_name(&base.alternatives[0]);
                        base_name == bn_types::HOST_NATIVE_HANDLE
                            || native_handle_aliases.contains(base_name.as_str())
                    }
                });
            let mut members = HashMap::new();
            let mut constructor = None;
            for statement in statements {
                match statement {
                    Statement::Binding {
                        name: member_name,
                        type_ref,
                        is_static,
                        constant,
                        visibility,
                        ..
                    } if *kind != DeclarationKind::Class
                        || matches!(
                            *visibility,
                            Some(
                                crate::ast::Visibility::Public | crate::ast::Visibility::Protected
                            )
                        ) =>
                    {
                        members.insert(
                            member_name.clone(),
                            Member {
                                ty: qualify_local_type(module, type_from_reference(type_ref)),
                                is_static: *is_static,
                                visibility: MemberVisibility::of(*kind, *visibility),
                                overrides: false,
                                span: Span::unknown(),
                                mutable: !*constant,
                            },
                        );
                    }
                    Statement::MemberFunction {
                        name: member_name,
                        signature: Some(signature),
                        is_static,
                        visibility,
                        ..
                    } if *kind != DeclarationKind::Class
                        || matches!(
                            *visibility,
                            Some(
                                crate::ast::Visibility::Public | crate::ast::Visibility::Protected
                            )
                        ) =>
                    {
                        members.insert(
                            member_name.clone(),
                            Member {
                                ty: qualify_local_type(module, function_type(signature)),
                                is_static: *is_static,
                                visibility: MemberVisibility::of(*kind, *visibility),
                                overrides: false,
                                span: Span::unknown(),
                                mutable: false,
                            },
                        );
                    }
                    Statement::MemberFunction {
                        name: member_name,
                        parameters,
                        visibility,
                        ..
                    } if member_name == "CONSTRUCTOR" => {
                        constructor = Some(Constructor {
                            parameters: parameters
                                .iter()
                                .map(|parameter| {
                                    qualify_local_type(
                                        module,
                                        type_from_reference(&parameter.type_ref),
                                    )
                                })
                                .collect(),
                            public: *visibility == Some(crate::ast::Visibility::Public),
                        });
                    }
                    _ => {}
                }
            }
            let field_order = if *kind == DeclarationKind::Struct {
                statements
                    .iter()
                    .filter_map(|statement| {
                        let Statement::Binding {
                            name: member_name,
                            type_ref,
                            is_static: false,
                            ..
                        } = statement
                        else {
                            return None;
                        };
                        Some(RecordMember {
                            name: member_name.clone(),
                            ty: qualify_local_type(module, type_from_reference(type_ref)),
                            span: Span::unknown(),
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            catalog.insert(
                (module.id, name.clone()),
                ImportedTypeInfo {
                    kind: *kind,
                    members,
                    constructor,
                    field_order,
                    is_native_handle,
                    interfaces: interfaces
                        .iter()
                        .filter_map(|interface| match interface.split_once('.') {
                            None => Some(format!("#{}.{interface}", module.id.0)),
                            // Named through this module's own alias; an
                            // unknown alias is that module's own error.
                            Some((alias, name)) => aliases
                                .get(alias)
                                .map(|target| format!("#{}.{name}", target.0)),
                        })
                        .collect(),
                },
            );
        }
    }
    catalog
}

/// The canonical HOST type `name` denotes through one of `program`'s own
/// `IMPORT HOST.<Capability> AS <alias>` imports (`Net.Address` →
/// `HOST.Net.Address`), so a library signature and the program that calls it
/// agree on the type identity.
fn host_member_type(program: &Program, name: &str) -> Option<Type> {
    let (alias, exported) = name.split_once('.')?;
    program.items.iter().find_map(|item| match item {
        Item::Import {
            path,
            alias: import_alias,
            ..
        } if import_alias == alias => match path.as_slice() {
            [_, capability]
                if crate::host_spec::capability(capability)
                    .is_some_and(|known| known.owner() == path.join(".")) =>
            {
                host_capability_type(capability, Span::unknown())
                    .ok()
                    .and_then(|ty| canonical_host_member_type(&ty, exported))
            }
            _ => None,
        },
        _ => None,
    })
}

/// `ty` as a module that imports `module` sees it: `module`'s own
/// declarations become `ImportedNamed` of `module`, and a type `module`
/// names through one of its own BN imports (`S.Circle` under
/// `IMPORT Shapes AS S`, or `A` under `IMPORT M.E AS A`) becomes the
/// imported module's type, so a library signature and its caller agree on
/// the type's identity.
pub(crate) fn qualify_local_type(module: &crate::module_graph::LoadedModule, ty: Type) -> Type {
    let imports = module_imports(module);
    let selectors = export_selectors(module);
    qualify(module.id, &module.program, &imports, &selectors, ty)
}

fn qualify(
    module: ModuleId,
    program: &Program,
    imports: &HashMap<String, ModuleId>,
    selectors: &HashMap<String, String>,
    ty: Type,
) -> Type {
    let is_local = |name: &str| {
        program.items.iter().any(|item| {
            matches!(item, Item::Declaration { name: declaration, .. } if declaration == name)
        })
    };
    let recurse = |ty: Type| qualify(module, program, imports, selectors, ty);
    match ty {
        Type::Named(name) if is_local(&name) => Type::ImportedNamed { module, name },
        Type::Named(name) => {
            let through_import = match name.split_once('.') {
                Some((alias, exported)) if !selectors.contains_key(alias) => imports
                    .get(alias)
                    .map(|target| (*target, exported.to_owned())),
                Some(_) => None,
                None => selectors.get(&name).and_then(|exported| {
                    imports.get(&name).map(|target| (*target, exported.clone()))
                }),
            };
            match through_import {
                Some((target, exported)) => Type::ImportedNamed {
                    module: target,
                    name: exported,
                },
                None => host_member_type(program, &name).unwrap_or(Type::Named(name)),
            }
        }
        Type::TypeName(name) if is_local(&name) => Type::ImportedTypeName { module, name },
        Type::Alternative(types) => Type::Alternative(types.into_iter().map(recurse).collect()),
        Type::Function {
            parameters,
            return_type,
        } => Type::Function {
            parameters: parameters.into_iter().map(recurse).collect(),
            return_type: Box::new(recurse(*return_type)),
        },
        Type::Vector {
            element,
            dimensions,
        } => Type::Vector {
            element: Box::new(recurse(*element)),
            dimensions,
        },
        Type::Pointer { element, length } => Type::Pointer {
            element: Box::new(recurse(*element)),
            length,
        },
        ty => ty,
    }
}

/// Alias → exported name for `IMPORT M.E AS A` imports (0.5.2 I1).
pub(crate) fn export_selectors(
    module: &crate::module_graph::LoadedModule,
) -> HashMap<String, String> {
    let mut selectors = module.export_selectors.iter();
    module
        .program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Import { path, alias, .. }
                if path
                    .first()
                    .is_some_and(|part| part != bn_catalog::text("frontend", "msg.host_3")) =>
            {
                selectors
                    .next()
                    .expect("module graph selector order")
                    .as_ref()
                    .map(|export| (alias.clone(), export.clone()))
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn module_imports(
    module: &crate::module_graph::LoadedModule,
) -> HashMap<String, ModuleId> {
    let mut imported_ids = module.imports.iter();
    module
        .program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Import { path, alias, .. }
                if path
                    .first()
                    .is_some_and(|part| part != bn_catalog::text("frontend", "msg.host_3")) =>
            {
                Some((
                    alias.clone(),
                    *imported_ids.next().expect("module graph import order"),
                ))
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn validate_implemented_interfaces(
    program: &Program,
    imported_types: &HashMap<(ModuleId, String), ImportedTypeInfo>,
    module_imports: &HashMap<String, ModuleId>,
    class_members: &HashMap<String, HashMap<String, Member>>,
) -> Result<(), Diagnostic> {
    let interfaces = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Declaration {
                kind: DeclarationKind::Interface,
                name,
                statements,
                ..
            } => Some((name.as_str(), statements)),
            _ => None,
        })
        .collect::<std::collections::HashMap<_, _>>();
    for item in &program.items {
        let Item::Declaration {
            kind: DeclarationKind::Class,
            name,
            interfaces: implemented,
            span,
            ..
        } = item
        else {
            continue;
        };
        for interface in implemented {
            let required = if let Some(required) = interfaces.get(interface.as_str()) {
                required
                    .iter()
                    .filter_map(|statement| match statement {
                        Statement::MemberFunction {
                            name,
                            signature: Some(signature),
                            ..
                        } => Some((name.clone(), function_type(signature))),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            } else if let Some((alias, name)) = interface.split_once('.') {
                let module = module_imports
                    .get(alias)
                    .ok_or_else(|| name_not_found(alias, "the imports of this module", *span))?;
                let info = imported_types
                    .get(&(*module, name.into()))
                    .ok_or_else(|| name_not_found(interface, "the declared interfaces", *span))?;
                if info.kind != DeclarationKind::Interface {
                    return Err(type_mismatch(
                        "INTERFACE",
                        format!("'{interface}' is not an INTERFACE"),
                        "interface implementation",
                        *span,
                    ));
                }
                info.members
                    .iter()
                    .filter(|(_, member)| matches!(member.ty, Type::Function { .. }))
                    .map(|(name, member)| (name.clone(), member.ty.clone()))
                    .collect::<Vec<_>>()
            } else {
                return Err(name_not_found(interface, "the declared interfaces", *span));
            };
            for (method, required_signature) in required {
                let implementation = class_members
                    .get(name)
                    .and_then(|members| members.get(&method));
                if implementation.is_none_or(|member| {
                    member.visibility == MemberVisibility::Private
                        || member.is_static
                        || member.ty != required_signature
                }) {
                    return Err(type_mismatch(
                        format!("PUBLIC instance FUNCTION {method} matching {interface}"),
                        "missing/private/static/incompatible implementation",
                        "interface implementation",
                        *span,
                    ));
                }
            }
        }
    }
    Ok(())
}
