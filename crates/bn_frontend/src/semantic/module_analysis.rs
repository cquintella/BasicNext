#![allow(clippy::wildcard_imports)]
use super::unused_warnings::{unused_binding_warnings, unused_import_warnings};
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
    let empty_class_model = ClassModel::new();
    Ok(analyze_with_modules_mode(
        program,
        None,
        Arc::new(module_exports),
        module_imports,
        HashMap::new(),
        Arc::new(imported_types),
        &empty_class_model,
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
    let empty_class_model = ClassModel::new();
    analyze_with_modules_mode(
        program,
        None,
        Arc::new(module_exports),
        module_imports,
        HashMap::new(),
        Arc::new(imported_types),
        &empty_class_model,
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
    current_module: Option<ModuleId>,
    module_exports: Arc<HashMap<ModuleId, HashMap<String, Type>>>,
    module_imports: HashMap<String, ModuleId>,
    export_selectors: HashMap<String, String>,
    imported_types: Arc<HashMap<(ModuleId, String), ImportedTypeInfo>>,
    imported_class_model: &ClassModel,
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
        literal_trials: None,
    };
    analyzer.declare_imported_hierarchy(imported_class_model, current_module);
    analyzer.declare_globals(program)?;
    let module_constants =
        resolve_and_merge_constants(program, current_module, &analyzer, module_constants)?;
    validate_implemented_interfaces(
        program,
        &analyzer.imported_types,
        &analyzer.module_imports,
        &analyzer.export_selectors,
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
        struct_fields: merge_imported_struct_fields(
            analyzer.struct_fields,
            &analyzer.imported_types,
        ),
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
    exports: &HashMap<ModuleId, HashMap<String, Type>>,
) -> HashMap<(ModuleId, String), ConstantValue> {
    let mut constants = HashMap::new();
    for module in &graph.modules {
        let imports = module_imports(module);
        let evaluated = const_eval::evaluate_module_constants_best_effort(
            &module.program,
            &imports,
            &constants,
            exports,
        );
        for (name, value) in evaluated {
            constants.insert((module.id, name), value);
        }
    }
    constants
}

type ModuleConstants = Arc<HashMap<(ModuleId, String), ConstantValue>>;

fn merge_imported_struct_fields(
    mut fields: HashMap<String, Vec<RecordMember>>,
    imported_types: &HashMap<(ModuleId, String), ImportedTypeInfo>,
) -> HashMap<String, Vec<RecordMember>> {
    #[expect(
        clippy::iter_over_hash_type,
        reason = "each imported STRUCT inserts its own key: the order changes nothing"
    )]
    for ((module, name), info) in imported_types {
        if info.kind == DeclarationKind::Struct {
            fields.insert(format!("#{}.{}", module.0, name), info.field_order.clone());
        }
    }
    fields
}

fn resolve_and_merge_constants(
    program: &Program,
    current_module: Option<ModuleId>,
    analyzer: &Analyzer,
    module_constants: ModuleConstants,
) -> Result<ModuleConstants, Diagnostic> {
    let local_constants = const_eval::resolve_program_constants(
        program,
        &analyzer.module_imports,
        &module_constants,
        &analyzer.module_exports,
        &|type_ref| analyzer.resolve_reference(type_ref),
        &|declared, actual| analyzer.compatible(declared, actual),
    )?;
    if local_constants.is_empty() {
        return Ok(module_constants);
    }
    let mut merged = (*module_constants).clone();
    let owner = current_module.unwrap_or(ModuleId(0));
    for (name, value) in local_constants {
        merged.insert((owner, name), value);
    }
    Ok(Arc::new(merged))
}

fn native_handle_aliases(program: &Program) -> HashSet<&str> {
    program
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
        .collect()
}

fn is_native_handle_base_ref(
    base_class: Option<&TypeReference>,
    native_aliases: &HashSet<&str>,
) -> bool {
    base_class.is_some_and(|base| {
        base.alternatives.len() == 1 && {
            let base_name = qualified_type_name(&base.alternatives[0]);
            base_name == bn_types::HOST_NATIVE_HANDLE || native_aliases.contains(base_name.as_str())
        }
    })
}

fn parse_imported_class_key(key: &str) -> Option<(ModuleId, &str)> {
    let rest = key.strip_prefix('#')?;
    let (id_str, name) = rest.split_once('.')?;
    let id = id_str.parse::<u32>().ok()?;
    Some((ModuleId(id), name))
}

/// Direct class bases and implemented interfaces of every non-root module's
/// classes (including non-exported intermediate bases), in `#<module>.Name`
/// form so importers resolve cross-module upcasts and inherited interfaces.
pub(crate) fn imported_class_model(graph: &ModuleGraph) -> ClassModel {
    let mut user_classes = HashSet::new();
    for module in &graph.modules {
        if module.id == graph.root {
            continue;
        }
        let native_aliases = native_handle_aliases(&module.program);
        for item in &module.program.items {
            if let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                base_class,
                ..
            } = item
                && !is_native_handle_base_ref(base_class.as_ref(), &native_aliases)
            {
                user_classes.insert((module.id, name.clone()));
            }
        }
    }

    let mut model = ClassModel::new();
    for module in &graph.modules {
        if module.id == graph.root {
            continue;
        }
        let aliases = module_imports(module);
        let selectors = export_selectors(module);
        let native_aliases = native_handle_aliases(&module.program);
        let local_interfaces = module
            .program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Declaration {
                    kind: DeclarationKind::Interface,
                    name,
                    ..
                } => Some(name.as_str()),
                _ => None,
            })
            .collect::<HashSet<_>>();
        for item in &module.program.items {
            let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                base_class,
                interfaces,
                ..
            } = item
            else {
                continue;
            };
            let class_key = format!("#{}.{name}", module.id.0);
            for interface in interfaces {
                let resolved = match interface.split_once('.') {
                    Some((alias, iface_name)) => aliases
                        .get(alias)
                        .map(|target| format!("#{}.{iface_name}", target.0)),
                    None if !local_interfaces.contains(interface.as_str()) => {
                        selectors.get(interface).and_then(|exported| {
                            aliases
                                .get(interface)
                                .map(|target| format!("#{}.{exported}", target.0))
                        })
                    }
                    None => Some(format!("#{}.{interface}", module.id.0)),
                };
                if let Some(resolved) = resolved {
                    model.add_interface(&class_key, resolved);
                }
            }
            if !is_native_handle_base_ref(base_class.as_ref(), &native_aliases)
                && let Some(base_ref) = base_class
                && base_ref.alternatives.len() == 1
                && let Type::ImportedNamed {
                    module: base_module,
                    name: base_name,
                } = qualify_local_type(module, type_from_reference(base_ref))
                && user_classes.contains(&(base_module, base_name.clone()))
            {
                model.add_base(&class_key, format!("#{}.{base_name}", base_module.0));
            }
        }
    }
    model
}

fn collect_declared_imported_members(
    module: &crate::module_graph::LoadedModule,
    kind: DeclarationKind,
    statements: &[Statement],
) -> (Vec<(String, Member)>, Option<Constructor>) {
    let mut members = Vec::new();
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
            } if kind != DeclarationKind::Class
                || matches!(
                    *visibility,
                    Some(crate::ast::Visibility::Public | crate::ast::Visibility::Protected)
                ) =>
            {
                members.push((
                    member_name.clone(),
                    Member {
                        ty: qualify_local_type(module, type_from_reference(type_ref)),
                        is_static: *is_static,
                        kind: MemberKind::Field,
                        visibility: MemberVisibility::of(kind, *visibility),
                        overrides: false,
                        span: Span::unknown(),
                        mutable: !*constant,
                    },
                ));
            }
            Statement::MemberFunction {
                name: member_name,
                signature: Some(signature),
                is_static,
                visibility,
                ..
            } if kind != DeclarationKind::Class
                || matches!(
                    *visibility,
                    Some(crate::ast::Visibility::Public | crate::ast::Visibility::Protected)
                ) =>
            {
                members.push((
                    member_name.clone(),
                    Member {
                        ty: qualify_local_type(module, function_type(signature)),
                        is_static: *is_static,
                        kind: MemberKind::Method,
                        visibility: MemberVisibility::of(kind, *visibility),
                        overrides: false,
                        span: Span::unknown(),
                        mutable: false,
                    },
                ));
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
                            qualify_local_type(module, type_from_reference(&parameter.type_ref))
                        })
                        .collect(),
                    public: *visibility == Some(crate::ast::Visibility::Public),
                });
            }
            _ => {}
        }
    }
    (members, constructor)
}

fn struct_field_order(
    module: &crate::module_graph::LoadedModule,
    statements: &[Statement],
) -> Vec<RecordMember> {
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
}

fn merge_imported_class_members(
    exported_classes: Vec<(ModuleId, String)>,
    imported_hierarchy: &ClassModel,
    all_class_members: &HashMap<(ModuleId, String), Vec<(String, Member)>>,
    catalog: &mut HashMap<(ModuleId, String), ImportedTypeInfo>,
) {
    for (module, name) in exported_classes {
        let key = format!("#{}.{name}", module.0);
        let ancestors = imported_hierarchy.ancestors(&key);
        if ancestors.len() <= 1 {
            continue;
        }
        let mut merged = HashMap::new();
        let mut member_owners = std::collections::BTreeMap::new();
        for ancestor in ancestors.into_iter().skip(1).rev() {
            if let Some((anc_module, anc_name)) = parse_imported_class_key(ancestor)
                && let Some(anc_members) = all_class_members.get(&(anc_module, anc_name.to_owned()))
            {
                for (member_name, member) in anc_members {
                    merged.insert(member_name.clone(), member.clone());
                    member_owners.insert(member_name.clone(), (anc_module, anc_name.to_owned()));
                }
            }
        }
        if let Some(own_members) = all_class_members.get(&(module, name.clone())) {
            for (member_name, member) in own_members {
                merged.insert(member_name.clone(), member.clone());
                member_owners.remove(member_name);
            }
        }
        if let Some(info) = catalog.get_mut(&(module, name)) {
            info.members = merged;
            info.member_owners = member_owners;
        }
    }
}

pub(crate) fn imported_type_catalog(
    graph: &ModuleGraph,
    imported_hierarchy: &ClassModel,
) -> HashMap<(ModuleId, String), ImportedTypeInfo> {
    let mut catalog = HashMap::new();
    let mut all_class_members: HashMap<(ModuleId, String), Vec<(String, Member)>> = HashMap::new();
    let mut exported_classes = Vec::new();
    for module in &graph.modules {
        if module.id == graph.root {
            continue;
        }
        let native_aliases = native_handle_aliases(&module.program);
        for item in &module.program.items {
            let Item::Declaration {
                exported,
                kind,
                name,
                base_class,
                statements,
                ..
            } = item
            else {
                continue;
            };
            if *kind == DeclarationKind::Function {
                continue;
            }
            let (declared_members, constructor) =
                collect_declared_imported_members(module, *kind, statements);
            if *kind == DeclarationKind::Class {
                all_class_members.insert((module.id, name.clone()), declared_members.clone());
            }
            if !*exported {
                continue;
            }
            let is_native_handle = *kind == DeclarationKind::Class
                && is_native_handle_base_ref(base_class.as_ref(), &native_aliases);
            let field_order = if *kind == DeclarationKind::Struct {
                struct_field_order(module, statements)
            } else {
                Vec::new()
            };
            let members = declared_members.into_iter().collect();
            if *kind == DeclarationKind::Class {
                exported_classes.push((module.id, name.clone()));
            }
            catalog.insert(
                (module.id, name.clone()),
                ImportedTypeInfo {
                    kind: *kind,
                    members,
                    member_owners: std::collections::BTreeMap::new(),
                    constructor,
                    field_order,
                    is_native_handle,
                },
            );
        }
    }
    merge_imported_class_members(
        exported_classes,
        imported_hierarchy,
        &all_class_members,
        &mut catalog,
    );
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

fn imported_interface_methods(
    interface: &str,
    module: ModuleId,
    exported_name: &str,
    imported_types: &HashMap<(ModuleId, String), ImportedTypeInfo>,
    span: Span,
) -> Result<Vec<(String, Type)>, Diagnostic> {
    let info = imported_types
        .get(&(module, exported_name.to_owned()))
        .ok_or_else(|| name_not_found(interface, "the declared interfaces", span))?;
    if info.kind != DeclarationKind::Interface {
        return Err(type_mismatch(
            "INTERFACE",
            format!("'{interface}' is not an INTERFACE"),
            "interface implementation",
            span,
        ));
    }
    let mut methods = info
        .members
        .iter()
        .filter(|(_, member)| matches!(member.ty, Type::Function { .. }))
        .map(|(name, member)| (name.clone(), member.ty.clone()))
        .collect::<Vec<_>>();
    methods.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(methods)
}

pub(crate) fn validate_implemented_interfaces(
    program: &Program,
    imported_types: &HashMap<(ModuleId, String), ImportedTypeInfo>,
    module_imports: &HashMap<String, ModuleId>,
    export_selectors: &HashMap<String, String>,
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
                let interface_members = class_members.get(interface.as_str());
                required
                    .iter()
                    .filter_map(|statement| match statement {
                        Statement::MemberFunction {
                            name,
                            signature: Some(signature),
                            ..
                        } => {
                            let ty = interface_members
                                .and_then(|members| members.get(name))
                                .map_or_else(
                                    || function_type(signature),
                                    |member| member.ty.clone(),
                                );
                            Some((name.clone(), ty))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            } else if let Some((alias, exported_name)) = interface.split_once('.') {
                let module = module_imports
                    .get(alias)
                    .ok_or_else(|| name_not_found(alias, "the imports of this module", *span))?;
                imported_interface_methods(
                    interface,
                    *module,
                    exported_name,
                    imported_types,
                    *span,
                )?
            } else if let Some(exported_name) = export_selectors.get(interface)
                && let Some(module) = module_imports.get(interface)
            {
                imported_interface_methods(
                    interface,
                    *module,
                    exported_name,
                    imported_types,
                    *span,
                )?
            } else {
                return Err(name_not_found(interface, "the declared interfaces", *span));
            };
            for (method, required_signature) in required {
                let implementation = class_members
                    .get(name)
                    .and_then(|members| members.get(&method));
                if implementation.is_none_or(|member| {
                    member.visibility != MemberVisibility::Public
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
