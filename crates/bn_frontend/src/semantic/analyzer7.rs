#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

impl Analyzer {
    pub(crate) fn declare_global(
        &mut self,
        name: &str,
        ty: Type,
        constant: bool,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let symbol = self.symbol(ty, constant);
        if self.globals.insert(name.into(), symbol).is_some() {
            return Err(duplicate_name(name, span));
        }
        let record = self.globals.get(name).expect("inserted global").clone();
        self.record_symbol(name, &record, span);
        Ok(())
    }
    pub(crate) fn declare_local(
        &mut self,
        locals: &mut HashMap<String, Symbol>,
        name: &str,
        ty: Type,
        constant: bool,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if locals.contains_key(name) {
            return Err(duplicate_name(name, span));
        }
        let symbol = self.symbol(ty, constant);
        locals.insert(name.into(), symbol);
        let record = locals.get(name).expect("inserted local").clone();
        self.record_symbol(name, &record, span);
        Ok(())
    }
    /// A parameter is a constant binding: the callee cannot assign to it,
    /// so the caller's argument stays alive for the whole call (0.6.md,
    /// "Memory model (ARC)", "Parameter"; Swift SE-0003).
    pub(crate) fn declare_parameter(
        &mut self,
        locals: &mut HashMap<String, Symbol>,
        name: &str,
        ty: Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.declare_local(locals, name, ty, true, span)?;
        locals.get_mut(name).expect("declared parameter").parameter = true;
        Ok(())
    }
    pub(crate) fn symbol(&mut self, ty: Type, constant: bool) -> Symbol {
        let symbol = Symbol {
            id: SymbolId(self.next_symbol),
            type_id: TypeId(self.next_type),
            declared_ty: ty.clone(),
            ty,
            constant,
            parameter: false,
        };
        self.next_symbol += 1;
        self.next_type += 1;
        symbol
    }
    pub(crate) fn record_symbol(&mut self, name: &str, symbol: &Symbol, span: Span) {
        self.symbols.push(ResolvedSymbol {
            id: symbol.id,
            type_id: symbol.type_id,
            name: name.into(),
            type_name: display(&symbol.ty),
            ty: symbol.ty.clone(),
            constant: symbol.constant,
            span,
        });
    }
    pub(crate) fn lookup<'a>(
        &'a self,
        name: &str,
        locals: &'a HashMap<String, Symbol>,
    ) -> Option<&'a Symbol> {
        locals.get(name).or_else(|| self.globals.get(name))
    }

    pub(crate) fn compatible(&self, expected: &Type, actual: &Type) -> bool {
        if matches!(expected, Type::Unknown) || matches!(actual, Type::Unknown) {
            return true;
        }
        if compatible(expected, actual) {
            return true;
        }
        if let (Some(expected), Some(actual)) =
            (nominal_identity(expected), nominal_identity(actual))
            && self.class_model.is_upcast(&actual, &expected)
        {
            return true;
        }
        match (expected, actual) {
            // `compatible` above already applied the literal-alternative rule;
            // retrying each alternative here would bypass it.
            (Type::Alternative(_), Type::IntegerLiteral(_) | Type::FloatLiteral) => false,
            (Type::Alternative(expected), actual) => expected
                .iter()
                .any(|expected| self.compatible(expected, actual)),
            (expected, Type::Alternative(actual)) => actual
                .iter()
                .all(|actual| self.compatible(expected, actual)),
            (
                Type::Vector {
                    element: expected,
                    dimensions: expected_dimensions,
                },
                Type::Vector {
                    element: actual,
                    dimensions: actual_dimensions,
                },
            ) => {
                (expected_dimensions == actual_dimensions
                    || open_first_dimension(expected_dimensions, actual_dimensions))
                    && (self.compatible(expected, actual)
                        || (open_first_dimension(expected_dimensions, actual_dimensions)
                            && is_float(expected)
                            && is_numeric(actual)))
            }
            (
                Type::Vector {
                    element: expected,
                    dimensions: expected_dimensions,
                },
                Type::Pointer {
                    element: actual,
                    length: _,
                },
            ) if open_first_dimension(expected_dimensions, &[u64::MAX])
                && (self.compatible(expected, actual)
                    || (is_float(expected) && is_numeric(actual))) =>
            {
                true
            }
            _ => false,
        }
    }

    pub(crate) fn member_owner(&self, class: &str, name: &str) -> Option<String> {
        // The nearest ancestor that declares `name`; otherwise the root of the
        // chain, where an inherited-member error is reported.
        let ancestors = self.class_model.ancestors(class);
        ancestors
            .iter()
            .find(|ancestor| {
                self.declared_members
                    .get(**ancestor)
                    .is_some_and(|members| members.contains(name))
            })
            .or(ancestors.last())
            .map(|owner| (*owner).to_string())
    }

    pub(crate) fn member_mutable(&self, object: &Type, name: &str) -> bool {
        match object {
            Type::Named(owner) | Type::TypeName(owner) => self
                .members
                .get(owner)
                .and_then(|members| members.get(name))
                .is_some_and(|member| member.mutable),
            Type::ImportedNamed {
                module,
                name: owner,
            }
            | Type::ImportedTypeName {
                module,
                name: owner,
            } => self
                .imported_types
                .get(&(*module, owner.clone()))
                .and_then(|info| info.members.get(name))
                .is_some_and(|member| member.mutable),
            Type::Alternative(alternatives) => alternatives
                .iter()
                .filter(|alternative| !matches!(alternative, Type::Null | Type::NotAvailable))
                .all(|alternative| self.member_mutable(alternative, name)),
            _ => false,
        }
    }

    pub(crate) fn validate_type_reference(
        &self,
        reference: &TypeReference,
        allow_open: bool,
    ) -> Result<(), Diagnostic> {
        validate_type_reference(reference)?;
        if !self.allow_variable_vectors {
            for atom in &reference.alternatives {
                reject_open_vector(atom, allow_open)?;
            }
        }
        for atom in &reference.alternatives {
            let ty = type_from_atom(atom);
            let name = match ty {
                Type::Named(name) => name,
                Type::Pointer { element, .. } => match *element {
                    Type::Named(name) => name,
                    _ => continue,
                },
                _ => continue,
            };
            if name == "VOID" {
                continue;
            }
            if matches!(
                name.as_str(),
                "DATE" | "TIME" | "TIMEZONE" | "Error" | "Task"
            ) || self.declaration_kinds.contains_key(&name)
            {
                continue;
            }
            if let Some((alias, exported_name)) = name.split_once('.')
                && exported_name == "File"
                && self
                    .globals
                    .get(alias)
                    .is_some_and(|symbol| symbol.ty == Type::HostFileSystem)
            {
                continue;
            }
            if let Some((alias, _)) = name.split_once('.')
                && self
                    .globals
                    .get(alias)
                    .is_some_and(|symbol| symbol.ty == Type::HostNet)
            {
                continue;
            }
            if let Some((alias, _)) = name.split_once('.')
                && self
                    .globals
                    .get(alias)
                    .is_some_and(|symbol| symbol.ty == Type::HostExec || symbol.ty == Type::HostEnv)
            {
                continue;
            }
            if let Some((alias, exported_name)) = name.split_once('.')
                && let Some(Type::Module(module)) = self.globals.get(alias).map(|symbol| &symbol.ty)
                && self
                    .module_exports
                    .get(module)
                    .is_some_and(|exports| exports.contains_key(exported_name))
            {
                continue;
            }
            // `IMPORT M.E AS A` binds `A` to one exported type (0.5.2 I1).
            if !name.contains('.')
                && self
                    .globals
                    .get(&name)
                    .is_some_and(|symbol| matches!(symbol.ty, Type::ImportedTypeName { .. }))
            {
                continue;
            }
            return Err(error(
                DiagId::UNKNOWN_TYPE,
                format!("type '{name}' is not declared or imported"),
                atom.span,
            ));
        }
        Ok(())
    }

    pub(crate) fn resolve_reference(&self, reference: &TypeReference) -> Type {
        self.resolve_type(type_from_reference(reference))
    }
}

/// The class-relation identity of a nominal type: a local class or interface
/// by its name, an imported one as `#<module>.Name`.
fn nominal_identity(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) => Some(name.clone()),
        Type::ImportedNamed { module, name } => Some(format!("#{}.{name}", module.0)),
        _ => None,
    }
}

/// `T[]` is an open first dimension on a parameter, including a parameter of
/// a `FUNCTION` type. A later open dimension, and an open dimension on a
/// local, field or return type, is rejected (0.6.md, vectors, A8).
fn reject_open_vector(atom: &crate::ast::TypeAtom, allow_open: bool) -> Result<(), Diagnostic> {
    match atom.name.as_str() {
        "POINTER" => Ok(()),
        "FUNCTION" => reject_function_open(&atom.parts, atom.span),
        _ => reject_bracket_open(&atom.parts, allow_open, atom.span),
    }
}

fn reject_function_open(parts: &[String], span: Span) -> Result<(), Diagnostic> {
    let Some(close) = super::analyzer8::matching_right_paren(parts) else {
        return Ok(());
    };
    for parameter in split_top(&parts[1..close], "Comma") {
        reject_type_tokens(type_tokens(parameter), true, span)?;
    }
    if parts.get(close + 1).map(String::as_str) == Some("AS") {
        reject_type_tokens(&parts[close + 2..], false, span)?;
    }
    Ok(())
}

fn reject_type_tokens(tokens: &[String], allow_open: bool, span: Span) -> Result<(), Diagnostic> {
    for alternative in split_top(tokens, "OR") {
        let Some(name) = alternative.first() else {
            continue;
        };
        match name.as_str() {
            "POINTER" => {}
            "FUNCTION" => reject_function_open(&alternative[1..], span)?,
            _ => reject_bracket_open(&alternative[1..], allow_open, span)?,
        }
    }
    Ok(())
}

fn type_tokens(tokens: &[String]) -> &[String] {
    let mut depth = 0_i32;
    for (index, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "LeftParen" | "LeftBracket" => depth += 1,
            "RightParen" | "RightBracket" => depth -= 1,
            "AS" if depth == 0 => return &tokens[index + 1..],
            _ => {}
        }
    }
    tokens
}

fn reject_bracket_open(parts: &[String], allow_open: bool, span: Span) -> Result<(), Diagnostic> {
    let mut index = 0;
    let mut dimension = 0_usize;
    let mut depth = 0_i32;
    while index < parts.len() {
        match parts[index].as_str() {
            "LeftParen" => {
                depth += 1;
                index += 1;
            }
            "RightParen" => {
                depth -= 1;
                index += 1;
            }
            "LeftBracket" if depth == 0 => {
                let empty = parts.get(index + 1).map(String::as_str) == Some("RightBracket");
                if empty && dimension != 0 {
                    return Err(type_mismatch(
                        bn_catalog::text(
                            "frontend",
                            "msg.open_dimension_in_the_first_position_only",
                        ),
                        bn_catalog::text("frontend", "msg.open_dimension_after_a_fixed_dimension"),
                        bn_catalog::text("frontend", "msg.vector_type"),
                        span,
                    ));
                }
                if empty && !allow_open {
                    return Err(error(
                        DiagId::INVALID_VECTOR_TYPE,
                        "variable-length vectors are reserved for the BNData library",
                        span,
                    ));
                }
                if empty {
                    dimension += 1;
                    index += 2;
                    continue;
                }
                let mut nested = 1_i32;
                index += 1;
                while index < parts.len() && nested != 0 {
                    match parts[index].as_str() {
                        "LeftBracket" => nested += 1,
                        "RightBracket" => nested -= 1,
                        _ => {}
                    }
                    index += 1;
                }
                dimension += 1;
            }
            _ => index += 1,
        }
    }
    Ok(())
}

fn split_top<'a>(tokens: &'a [String], separator: &str) -> Vec<&'a [String]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0_i32;
    for (index, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "LeftParen" | "LeftBracket" => depth += 1,
            "RightParen" | "RightBracket" => depth -= 1,
            word if word == separator && depth == 0 => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts
}
