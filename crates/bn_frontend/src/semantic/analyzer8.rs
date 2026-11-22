#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
    pub(crate) fn resolve_type(&self, ty: Type) -> Type {
        match ty {
            Type::Named(name) => {
                // `FS.File` names the alias `FS`; `C` (IMPORT Shapes.Circle
                // AS C) names the alias itself.
                let alias = name
                    .split_once('.')
                    .map_or(name.as_str(), |(alias, _)| alias);
                if self.globals.contains_key(alias) {
                    self.type_alias_uses.borrow_mut().insert(alias.to_owned());
                }
                if let Some((alias, exported_name)) = name.split_once('.')
                    && self
                        .globals
                        .get(alias)
                        .is_some_and(|symbol| symbol.ty == Type::HostNet)
                {
                    return Type::Named(format!("HOST.Net.{exported_name}"));
                }
                if let Some((alias, exported_name)) = name.split_once('.')
                    && self
                        .globals
                        .get(alias)
                        .is_some_and(|symbol| symbol.ty == Type::HostExec)
                {
                    return Type::Named(format!("HOST.Exec.{exported_name}"));
                }
                if let Some((alias, exported_name)) = name.split_once('.')
                    && self
                        .globals
                        .get(alias)
                        .is_some_and(|symbol| symbol.ty == Type::HostEnv)
                {
                    return Type::Named(format!("HOST.Env.{exported_name}"));
                }
                if let Some((alias, exported_name)) = name.split_once('.')
                    && exported_name == "File"
                    && self
                        .globals
                        .get(alias)
                        .is_some_and(|symbol| symbol.ty == Type::HostFileSystem)
                {
                    // The canonical file type whatever the alias (`AS Disk`
                    // → `Disk.File`), as HOST.Net types are canonical.
                    return Type::Named("FS.File".into());
                }
                if let Some((alias, exported_name)) = name.split_once('.')
                    && let Some(Type::Module(module)) =
                        self.globals.get(alias).map(|symbol| &symbol.ty)
                    && matches!(
                        self.module_exports
                            .get(module)
                            .and_then(|exports| exports.get(exported_name)),
                        Some(Type::ImportedTypeName { .. })
                    )
                {
                    return Type::ImportedNamed {
                        module: *module,
                        name: exported_name.into(),
                    };
                }
                if let Some(Type::ImportedTypeName {
                    module,
                    name: exported_name,
                }) = self.globals.get(&name).map(|symbol| &symbol.ty)
                {
                    return Type::ImportedNamed {
                        module: *module,
                        name: exported_name.clone(),
                    };
                }
                Type::Named(name)
            }
            Type::Alternative(types) => {
                Type::Alternative(types.into_iter().map(|ty| self.resolve_type(ty)).collect())
            }
            Type::Function {
                parameters,
                return_type,
            } => Type::Function {
                parameters: parameters
                    .into_iter()
                    .map(|ty| self.resolve_type(ty))
                    .collect(),
                return_type: Box::new(self.resolve_type(*return_type)),
            },
            Type::Vector {
                element,
                dimensions,
            } => Type::Vector {
                element: Box::new(self.resolve_type(*element)),
                dimensions,
            },
            Type::Pointer { element, length } => Type::Pointer {
                element: Box::new(self.resolve_type(*element)),
                length,
            },
            ty => ty,
        }
    }

    pub(crate) fn type_requires_initializer(&self, ty: &Type) -> bool {
        match ty {
            Type::Alternative(_) | Type::Pointer { .. } | Type::Function { .. } => true,
            // A program cannot construct an `Error`, so it has no default
            // (error.md, "No default value"), nor do vectors of it.
            Type::Named(name) | Type::TypeName(name) if name == "Error" || name == "Task" => true,
            Type::ImportedNamed { name, .. } | Type::ImportedTypeName { name, .. }
                if name == "Error" =>
            {
                true
            }
            // A vector has a default only when its element has one: `Box[2]`,
            // an interface vector and `Error[2]` need `=` (0.6.md, defaults).
            Type::Vector { element, .. } => self.type_requires_initializer(element),
            Type::Named(name) | Type::TypeName(name) => matches!(
                self.declaration_kinds.get(name),
                Some(DeclarationKind::Class | DeclarationKind::Interface)
            ),
            Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => self
                .imported_types
                .get(&(*module, name.clone()))
                .is_some_and(|info| {
                    matches!(
                        info.kind,
                        DeclarationKind::Class | DeclarationKind::Interface
                    )
                }),
            _ => false,
        }
    }

    pub(crate) fn sizeof_type(&self, ty: &Type, span: Span) -> Result<Type, Diagnostic> {
        if self.sizeof_rejected(ty) {
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.value_with_defined_byte_size"),
                display(ty),
                "SIZEOF",
                span,
            ));
        }
        if matches!(ty, Type::String)
            || matches!(ty, Type::Vector { element, .. } if self.sizeof_allowed(element))
        {
            if let Some(size) = self.byte_size(ty) {
                require_integer_fit(Some(size), span)?;
            }
            return Ok(Type::Integer(IntegerType::Int32));
        }
        match self.byte_size(ty) {
            Some(size) => {
                require_integer_fit(Some(size), span)?;
                Ok(Type::Integer(IntegerType::Int32))
            }
            None => Err(type_mismatch(
                bn_catalog::text("frontend", "msg.value_with_defined_byte_size"),
                display(ty),
                "SIZEOF",
                span,
            )),
        }
    }

    /// Pointer, object, interface, `TIMEZONE`, function and alternative have
    /// no `SIZEOF` (0.6.md). A vector of those is unsized too.
    fn sizeof_rejected(&self, ty: &Type) -> bool {
        match ty {
            Type::Pointer { .. } | Type::Function { .. } | Type::Alternative(_) => true,
            Type::Named(name) | Type::TypeName(name) => {
                name == "TIMEZONE"
                    || matches!(
                        self.declaration_kinds.get(name),
                        Some(DeclarationKind::Class | DeclarationKind::Interface)
                    )
            }
            Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
                name == "TIMEZONE"
                    || self
                        .imported_types
                        .get(&(*module, name.clone()))
                        .is_some_and(|info| {
                            matches!(
                                info.kind,
                                DeclarationKind::Class | DeclarationKind::Interface
                            )
                        })
            }
            Type::Vector { element, .. } => self.sizeof_rejected(element),
            _ => false,
        }
    }

    pub(crate) fn sizeof_allowed(&self, ty: &Type) -> bool {
        matches!(ty, Type::String)
            || static_size_of(ty).is_some()
            || self.byte_size(ty).is_some()
            || matches!(ty, Type::Vector { element, .. } if self.sizeof_allowed(element))
    }

    pub(crate) fn byte_size(&self, ty: &Type) -> Option<u64> {
        if let Some(size) = static_size_of(ty) {
            return Some(size);
        }
        match ty {
            Type::Named(name) => self.layouts.get(name).copied(),
            Type::Vector {
                element,
                dimensions,
            } => self
                .byte_size(element)
                .and_then(|element| dimension_product(dimensions)?.checked_mul(element)),
            _ => None,
        }
    }

    pub(crate) fn compute_layouts(&mut self) -> Result<(), Diagnostic> {
        let mut names: Vec<String> = self.declaration_kinds.keys().cloned().collect();
        names.sort();
        for name in names {
            self.ensure_layout(&name);
        }
        if let Some(span) = self.recursive_struct.take() {
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.struct_that_does_not_contain_itself"),
                bn_catalog::text("frontend", "msg.struct_that_contains_itself"),
                bn_catalog::text("frontend", "msg.struct_field"),
                span,
            ));
        }
        Ok(())
    }

    pub(crate) fn ensure_layout(&mut self, name: &str) -> Option<u64> {
        if let Some(size) = self.layouts.get(name) {
            return Some(*size);
        }
        let kind = *self.declaration_kinds.get(name)?;
        if !matches!(kind, DeclarationKind::Struct | DeclarationKind::Class) {
            return None;
        }
        let tracking = kind == DeclarationKind::Struct;
        if tracking && self.layout_active.iter().any(|active| active == name) {
            return None;
        }
        if tracking {
            self.layout_active.push(name.to_string());
        }
        let size = self.sum_layout(name);
        if tracking {
            self.layout_active.pop();
        }
        let size = size?;
        self.layouts.insert(name.to_string(), size);
        Some(size)
    }

    fn sum_layout(&mut self, name: &str) -> Option<u64> {
        let members = self.members.get(name)?.clone();
        let mut members: Vec<_> = members.into_values().collect();
        members.sort_by_key(|member| member.span.start.offset);
        let mut total = 0u64;
        for member in members {
            if member.is_static || matches!(member.ty, Type::Function { .. }) {
                continue;
            }
            let size = self.field_static_size(&member.ty, member.span)?;
            total = total.checked_add(size)?;
        }
        Some(total)
    }

    pub(crate) fn field_static_size(&mut self, ty: &Type, span: Span) -> Option<u64> {
        if let Some(size) = static_size_of(ty) {
            return Some(size);
        }
        match ty {
            Type::Named(name)
                if self.declaration_kinds.get(name) == Some(&DeclarationKind::Struct) =>
            {
                if self.layout_active.iter().any(|active| active == name) {
                    if self.recursive_struct.is_none() {
                        self.recursive_struct = Some(span);
                    }
                    return None;
                }
                self.ensure_layout(name)
            }
            Type::Vector {
                element,
                dimensions,
            } => {
                let element = self.field_static_size(element, span)?;
                dimension_product(dimensions)?.checked_mul(element)
            }
            _ => None,
        }
    }
}

pub(crate) fn declaration_type(kind: DeclarationKind, name: &str) -> Type {
    match kind {
        DeclarationKind::Function => Type::Unknown,
        _ => Type::TypeName(name.into()),
    }
}
pub(crate) fn function_type(signature: &FunctionSignature) -> Type {
    Type::Function {
        parameters: signature
            .parameters
            .iter()
            .map(|parameter| type_from_reference(&parameter.type_ref))
            .collect(),
        return_type: Box::new(type_from_reference(&signature.return_type)),
    }
}
pub(crate) fn type_from_reference(reference: &TypeReference) -> Type {
    let alternatives = reference
        .alternatives
        .iter()
        .map(type_from_atom)
        .collect::<Vec<_>>();
    match alternatives.as_slice() {
        [] => Type::Unknown,
        [ty] => ty.clone(),
        _ => Type::Alternative(alternatives),
    }
}
pub(crate) fn type_from_atom(atom: &crate::ast::TypeAtom) -> Type {
    if atom.name == "WEAK" {
        return atom
            .parts
            .first()
            .map_or(Type::Unknown, |name| Type::Named(name.clone()));
    }
    if atom.name == "FUNCTION" {
        return function_type_from_parts(&atom.parts);
    }
    if atom.name == "POINTER" {
        let element = pointer_element_type(&atom.parts);
        let length = pointer_length(&atom.parts);
        return Type::Pointer {
            element: Box::new(element),
            length,
        };
    }
    let name = qualified_type_name(atom);
    let base = match name.as_str() {
        "BOOLEAN" => Type::Boolean,
        "BYTE" | "INT8" | "INT16" | "INT32" | "INT64" | "UINT16" | "UINT32" | "UINT64"
        | "INTEGER" | "TIMESTAMP" => {
            Type::Integer(integer_type(atom.name.as_str()).expect("numeric type"))
        }
        "FLOAT32" | "FLOAT64" | "FLOAT" => {
            Type::Float(float_type(atom.name.as_str()).expect("float type"))
        }
        "STRING" => Type::String,
        "NULL" => Type::Null,
        "NA" => Type::NotAvailable,
        "EOF" => Type::EndOfFile,
        "POINTER" => Type::Unknown,
        name => Type::Named(name.into()),
    };
    match bracket_dimensions(&atom.parts) {
        BracketDimensions::Absent => base,
        BracketDimensions::Known(dimensions) => Type::Vector {
            element: Box::new(base),
            dimensions,
        },
        BracketDimensions::Expression => {
            let dimensions = atom
                .parts
                .windows(3)
                .filter(|parts| parts[0] == "LeftBracket" && parts[2] == "RightBracket")
                .filter_map(|parts| {
                    parse_integer(&parts[1]).and_then(|value| u64::try_from(value).ok())
                })
                .collect::<Vec<_>>();
            Type::Vector {
                element: Box::new(base),
                dimensions: if dimensions.is_empty() {
                    vec![u64::MAX]
                } else {
                    dimensions
                },
            }
        }
    }
}

enum BracketDimensions {
    Absent,
    /// Every bracket group is `[]` (`u64::MAX`) or an integer literal, in order.
    Known(Vec<u64>),
    /// A dimension is an expression (`INTEGER[n]`). Callers keep the older shape.
    Expression,
}

/// Bracket groups outside parentheses. `INTEGER[][3]` is `[MAX, 3]`.
fn bracket_dimensions(parts: &[String]) -> BracketDimensions {
    let mut index = 0;
    let mut depth = 0_i32;
    let mut found = false;
    let mut dimensions = Vec::new();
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
                found = true;
                if parts.get(index + 1).map(String::as_str) == Some("RightBracket") {
                    dimensions.push(u64::MAX);
                    index += 2;
                    continue;
                }
                if parts.get(index + 2).map(String::as_str) == Some("RightBracket")
                    && let Some(value) = parts.get(index + 1).and_then(|text| parse_integer(text))
                    && let Ok(value) = u64::try_from(value)
                {
                    dimensions.push(value);
                    index += 3;
                    continue;
                }
                return BracketDimensions::Expression;
            }
            _ => index += 1,
        }
    }
    if found {
        BracketDimensions::Known(dimensions)
    } else {
        BracketDimensions::Absent
    }
}

pub(crate) fn function_type_from_parts(parts: &[String]) -> Type {
    let Some(close) = matching_right_paren(parts) else {
        return Type::Unknown;
    };
    let parameter_tokens = &parts[1..close];
    let mut parameters = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    for index in 0..=parameter_tokens.len() {
        let separator =
            index == parameter_tokens.len() || (parameter_tokens[index] == "Comma" && depth == 0);
        if separator {
            if start < index {
                parameters.push(type_from_tokens(&parameter_tokens[start..index]));
            }
            start = index + 1;
            continue;
        }
        match parameter_tokens[index].as_str() {
            "LeftParen" | "LeftBracket" => depth += 1,
            "RightParen" | "RightBracket" => depth -= 1,
            _ => {}
        }
    }
    let return_type = parts
        .get(close + 1)
        .filter(|part| part.as_str() == "AS")
        .map_or(Type::Unknown, |_| type_from_tokens(&parts[close + 2..]));
    Type::Function {
        parameters,
        return_type: Box::new(return_type),
    }
}

pub(crate) fn matching_right_paren(parts: &[String]) -> Option<usize> {
    if parts.first()?.as_str() != "LeftParen" {
        return None;
    }
    let mut depth = 0;
    for (index, part) in parts.iter().enumerate() {
        match part.as_str() {
            "LeftParen" => depth += 1,
            "RightParen" => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn type_from_tokens(tokens: &[String]) -> Type {
    if tokens.len() >= 3 && tokens[1] == "AS" {
        return type_from_tokens(&tokens[2..]);
    }
    let mut alternatives = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    for index in 0..=tokens.len() {
        let separator = index == tokens.len() || (tokens[index] == "OR" && depth == 0);
        if separator {
            if start < index {
                alternatives.push(type_from_atom(&crate::ast::TypeAtom {
                    name: tokens[start].clone(),
                    parts: tokens[start + 1..index].to_vec(),
                    dimensions: Vec::new(),
                    span: default_span(),
                }));
            }
            start = index + 1;
            continue;
        }
        match tokens[index].as_str() {
            "LeftParen" | "LeftBracket" => depth += 1,
            "RightParen" | "RightBracket" => depth -= 1,
            _ => {}
        }
    }
    match alternatives.as_slice() {
        [ty] => ty.clone(),
        _ => Type::Alternative(alternatives),
    }
}
