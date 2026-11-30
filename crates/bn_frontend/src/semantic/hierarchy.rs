//! Class hierarchy: interfaces, bases, inherited members, overrides and `SUPER` constructors.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

impl Analyzer {
    /// The identity of an interface named in `IMPLEMENTS`: `alias.Name`
    /// resolves through this module's imports to `#<module>.Name`; a local
    /// name stays bare.
    pub(crate) fn interface_identity(&self, interface: &str) -> String {
        interface
            .split_once('.')
            .and_then(|(alias, name)| {
                let module = self.module_imports.get(alias)?;
                // `IMPLEMENTS Alias.Name` uses the import.
                self.type_alias_uses.borrow_mut().insert(alias.to_owned());
                Some(format!("#{}.{name}", module.0))
            })
            .unwrap_or_else(|| interface.to_string())
    }

    /// Imported classes enter the class relation with the interfaces their
    /// own module declares (`#<module>.Class` → `#<module>.Interface`), as
    /// resolved by `imported_type_catalog`, aliases included.
    pub(crate) fn declare_imported_interfaces(&mut self) {
        let mut imported = self
            .imported_types
            .iter()
            .filter(|(_, info)| info.kind == DeclarationKind::Class)
            .flat_map(|((module, class), info)| {
                info.interfaces
                    .iter()
                    .map(move |interface| (format!("#{}.{class}", module.0), interface.clone()))
            })
            .collect::<Vec<_>>();
        imported.sort();
        for (class, interface) in imported {
            self.class_model.add_interface(class, interface);
        }
    }

    pub(crate) fn declare_bases(&mut self, program: &Program) -> Result<(), Diagnostic> {
        for item in &program.items {
            let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                base_class: Some(base_class),
                ..
            } = item
            else {
                continue;
            };
            if base_class.alternatives.len() != 1 {
                return Err(type_mismatch(
                    "one CLASS name",
                    format!("{} alternatives", base_class.alternatives.len()),
                    "EXTENDS clause",
                    base_class.span,
                ));
            }
            let base = match self.resolve_reference(base_class) {
                Type::Named(base)
                    if self.declaration_kinds.get(&base) == Some(&DeclarationKind::Class) =>
                {
                    base
                }
                Type::ImportedNamed { module, name }
                    if self
                        .imported_types
                        .get(&(module, name.clone()))
                        .is_some_and(|info| info.kind == DeclarationKind::Class) =>
                {
                    if self.standard_modules.contains(&module) {
                        return Err(type_mismatch(
                            "user-defined CLASS",
                            "host/standard-library CLASS",
                            "EXTENDS clause",
                            base_class.span,
                        ));
                    }
                    let key = format!("#{}.{name}", module.0);
                    let info = self
                        .imported_types
                        .get(&(module, name))
                        .expect("checked above");
                    self.members.insert(key.clone(), info.members.clone());
                    if let Some(constructor) = &info.constructor {
                        self.constructors.insert(key.clone(), constructor.clone());
                    }
                    self.declared_members
                        .insert(key.clone(), info.members.keys().cloned().collect());
                    key
                }
                _ => {
                    let base = qualified_type_name(&base_class.alternatives[0]);
                    return Err(type_mismatch(
                        "declared CLASS",
                        format!("'{base}'"),
                        "EXTENDS clause",
                        base_class.span,
                    ));
                }
            };
            self.class_model.add_base(name.clone(), base);
        }
        for class in self.class_model.bases.keys() {
            let mut seen = std::collections::HashSet::new();
            let mut current = class.as_str();
            while let Some(base) = self.class_model.bases.get(current) {
                if !seen.insert(current) {
                    return Err(error(
                        DiagId::INHERITANCE_CYCLE,
                        "class inheritance must be acyclic",
                        Span::unknown(),
                    ));
                }
                current = base;
            }
        }
        Ok(())
    }

    pub(crate) fn inherit_members(&mut self) -> Result<(), Diagnostic> {
        // A class without EXTENDS has nothing to override (0.5.2 O2).
        // In name order, so the reported class and member are always the same.
        let mut classes = self.members.iter().collect::<Vec<_>>();
        classes.sort_by(|left, right| left.0.cmp(right.0));
        for (class, members) in classes {
            if self.class_model.bases.contains_key(class) {
                continue;
            }
            let mut members = members.iter().collect::<Vec<_>>();
            members.sort_by(|left, right| left.0.cmp(right.0));
            if let Some((name, member)) = members.into_iter().find(|(_, member)| member.overrides) {
                return Err(error(
                    DiagId::OVERRIDE_WITHOUT_BASE,
                    format!(
                        "'{class}.{name}' is marked OVERRIDE but '{class}' does not EXTEND a class"
                    ),
                    member.span,
                ));
            }
        }
        let mut pending = self.class_model.bases.keys().cloned().collect::<Vec<_>>();
        while !pending.is_empty() {
            let pending_classes = pending
                .iter()
                .cloned()
                .collect::<std::collections::HashSet<_>>();
            let mut next = Vec::new();
            let mut progressed = false;
            for class in pending {
                let base = self
                    .class_model
                    .bases
                    .get(&class)
                    .expect("base exists")
                    .clone();
                if self.class_model.bases.contains_key(&base) && pending_classes.contains(&base) {
                    next.push(class);
                    continue;
                }
                let base_members = self
                    .members
                    .get(&base)
                    .cloned()
                    .expect("base members exist");
                let own = self
                    .members
                    .get(&class)
                    .cloned()
                    .expect("class members exist");
                let mut inherited = base_members
                    .into_iter()
                    .filter(|(_, member)| member.visibility != MemberVisibility::Private)
                    .collect::<HashMap<_, _>>();
                // In name order, so the first override error a class reports is
                // always the same one.
                let own = own
                    .into_iter()
                    .collect::<std::collections::BTreeMap<_, _>>();
                for (name, member) in own {
                    Self::check_override(&class, &name, &member, inherited.get(&name))?;
                    inherited.insert(name, member);
                }
                self.members.insert(class, inherited);
                progressed = true;
            }
            if !progressed {
                return Err(error(
                    DiagId::INHERITANCE_CYCLE,
                    "class inheritance must be acyclic",
                    Span::unknown(),
                ));
            }
            pending = next;
        }
        Ok(())
    }

    /// O2 (0.5.2): an inherited method is replaced only with `OVERRIDE`, and
    /// `OVERRIDE` needs an overridable ancestor method with the same signature.
    fn check_override(
        class: &str,
        name: &str,
        member: &Member,
        base_member: Option<&Member>,
    ) -> Result<(), Diagnostic> {
        if member.overrides && member.is_static {
            return Err(error(
                DiagId::INVALID_OVERRIDE,
                format!("'{class}.{name}': STATIC methods are not virtual and take no OVERRIDE"),
                member.span,
            ));
        }
        match base_member {
            Some(base_member) => {
                let methods = matches!(member.ty, Type::Function { .. })
                    && matches!(base_member.ty, Type::Function { .. });
                let valid_override = methods
                    && !member.is_static
                    && !base_member.is_static
                    && member.visibility != MemberVisibility::Private
                    && member.ty == base_member.ty;
                if !valid_override {
                    return Err(error(
                        DiagId::INVALID_OVERRIDE,
                        format!("member '{class}.{name}' conflicts with inherited member"),
                        member.span,
                    ));
                }
                if !member.overrides {
                    return Err(error(
                        DiagId::OVERRIDE_REQUIRED,
                        format!(
                            "'{class}.{name}' overrides an inherited method: mark it OVERRIDE (PUBLIC OVERRIDE FUNCTION {name})"
                        ),
                        member.span,
                    ));
                }
                Ok(())
            }
            None if member.overrides => Err(error(
                DiagId::OVERRIDE_WITHOUT_BASE,
                format!(
                    "'{class}.{name}' is marked OVERRIDE but no ancestor declares an overridable method '{name}'"
                ),
                member.span,
            )),
            None => Ok(()),
        }
    }

    pub(crate) fn validate_super_constructors(&self, program: &Program) -> Result<(), Diagnostic> {
        for item in &program.items {
            let Item::Declaration {
                kind: DeclarationKind::Class,
                name,
                statements,
                ..
            } = item
            else {
                continue;
            };
            let Some(base) = self.class_model.bases.get(name) else {
                continue;
            };
            let constructor = statements.iter().find_map(|statement| match statement {
                Statement::MemberFunction {
                    name: method,
                    body: Some(body),
                    span,
                    ..
                } if method == "CONSTRUCTOR" => Some((body, *span)),
                _ => None,
            });
            let explicit = constructor.and_then(|(body, _)| body.statements.first()).is_some_and(
                |statement| matches!(statement, Statement::Call { expression, .. } if matches!(expression.kind, ExpressionKind::Call { ref callee, .. } if matches!(callee.kind, ExpressionKind::Super))),
            );
            if let Some((body, _)) = constructor {
                for (index, statement) in body.statements.iter().enumerate() {
                    if statement_uses_super(statement) && (!explicit || index != 0) {
                        return Err(error(
                            DiagId::INVALID_SUPER,
                            "SUPER(...) must be the first constructor statement",
                            statement_span(statement),
                        ));
                    }
                }
            }
            if !explicit
                && self
                    .constructors
                    .get(base)
                    .is_some_and(|constructor| !constructor.parameters.is_empty())
            {
                return Err(error(
                    DiagId::INVALID_SUPER,
                    format!("constructor for '{name}' must call SUPER(...)"),
                    constructor.map_or(Span::unknown(), |(_, span)| span),
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)] // Class members, constructors, and SELF share one pass.
    #[allow(clippy::too_many_lines)] // Class members, constructors, and SELF share one pass.
    pub(crate) fn analyze_declarations(&mut self, program: &Program) -> Result<(), Diagnostic> {
        for item in &program.items {
            let Item::Declaration {
                name,
                kind,
                signature,
                statements,
                ..
            } = item
            else {
                continue;
            };
            if *kind != DeclarationKind::Function {
                validate_member_names(statements)?;
                for statement in statements {
                    let Statement::MemberFunction {
                        name: member_name,
                        is_static,
                        parameters,
                        signature: member_signature,
                        span: member_span,
                        body,
                        ..
                    } = statement
                    else {
                        continue;
                    };
                    if matches!(member_name.as_str(), "CONSTRUCTOR" | "DESTRUCTOR") && *is_static {
                        return Err(error(
                            DiagId::INVALID_CONSTRUCTOR,
                            "CONSTRUCTOR and DESTRUCTOR must be instance functions",
                            *member_span,
                        ));
                    }
                    if member_name == "DESTRUCTOR" && !parameters.is_empty() {
                        return Err(error(
                            DiagId::INVALID_DESTRUCTOR,
                            "DESTRUCTOR must not declare parameters",
                            *member_span,
                        ));
                    }
                    if member_name == "DESTRUCTOR"
                        && let Some(body) = body
                    {
                        for statement in &body.statements {
                            if statement_uses_super(statement) {
                                return Err(error(
                                    DiagId::INVALID_SUPER,
                                    "there is no SUPER in a destructor; the chain is implicit",
                                    statement_span(statement),
                                ));
                            }
                        }
                    }
                    for parameter in parameters {
                        self.validate_type_reference(&parameter.type_ref, true)?;
                    }
                    if let Some(signature) = member_signature {
                        self.validate_type_reference(&signature.return_type, false)?;
                        for parameter in &signature.parameters {
                            self.validate_type_reference(&parameter.type_ref, true)?;
                        }
                    }
                }
            }
            let mut locals = HashMap::new();
            if let Some(signature) = signature {
                self.validate_type_reference(&signature.return_type, false)?;
                for parameter in &signature.parameters {
                    self.validate_type_reference(&parameter.type_ref, true)?;
                    self.declare_parameter(
                        &mut locals,
                        &parameter.name,
                        self.resolve_reference(&parameter.type_ref),
                        parameter.span,
                    )?;
                }
            }
            let return_type = signature
                .as_ref()
                .map(|signature| self.resolve_reference(&signature.return_type));
            self.record_return_type(signature.as_ref(), return_type.as_ref());
            let previous_class = std::mem::replace(
                &mut self.current_class,
                (*kind == DeclarationKind::Class).then(|| name.clone()),
            );
            if *kind == DeclarationKind::Class {
                self.declare_local(
                    &mut locals,
                    "SELF",
                    Type::Named(name.clone()),
                    true,
                    Span::unknown(),
                )?;
            }
            self.block(
                statements,
                &mut locals,
                &mut Vec::new(),
                *kind,
                name,
                return_type.as_ref(),
            )?;
            self.current_class = previous_class;
            if *kind == DeclarationKind::Function
                && let Some(signature) = signature
                && (!self.is_standard_module || !statements.is_empty())
            {
                validate_returns(
                    statements,
                    &signature.return_type,
                    name == "Start" || name == "__session_entry",
                )?;
            }
        }
        Ok(())
    }
}
