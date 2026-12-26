//! Type references: resolving and validating a written type, and building a `Type` from its tokens.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

/// The class-relation identity of a nominal type: a local class or interface
/// by its name, an imported one as `#<module>.Name`.
pub(crate) fn nominal_identity(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) => Some(name.clone()),
        Type::ImportedNamed { module, name } => Some(format!("#{}.{name}", module.0)),
        _ => None,
    }
}

/// `T[]` is an open first dimension on a parameter, including a parameter of
/// a `FUNCTION` type. A later open dimension, and an open dimension on a
/// local, field or return type, is rejected (0.7.md, vectors, A8).
fn reject_open_vector(atom: &crate::ast::TypeAtom, allow_open: bool) -> Result<(), Diagnostic> {
    match atom.name.as_str() {
        "POINTER" => Ok(()),
        "FUNCTION" => reject_function_open(&atom.parts, atom.span),
        _ => reject_bracket_open(&atom.parts, allow_open, atom.span),
    }
}

fn reject_function_open(parts: &[String], span: Span) -> Result<(), Diagnostic> {
    let Some(close) = matching_right_paren(parts) else {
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
                        "variable-length vectors are only allowed in library declarations",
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
        let Some((first, rest)) = atom.parts.split_first() else {
            return Type::Unknown;
        };
        let mut name = first.clone();
        let mut parts = rest.iter();
        while matches!(parts.next(), Some(part) if part == "Dot") {
            let Some(part) = parts.next() else { break };
            name.push('.');
            name.push_str(part);
        }
        return Type::Named(name);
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
                    span: Span::unknown(),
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

pub(crate) fn is_test_type(expression: &Expression) -> Option<Type> {
    match &expression.kind {
        ExpressionKind::TypeTest { type_ref, .. } => Some(type_from_reference(type_ref)),
        ExpressionKind::Literal(Literal::Null) => Some(Type::Null),
        ExpressionKind::Literal(Literal::NotAvailable) => Some(Type::NotAvailable),
        ExpressionKind::Literal(Literal::EndOfFile) => Some(Type::EndOfFile),
        ExpressionKind::Literal(Literal::Special(_)) => Some(Type::FloatLiteral),
        ExpressionKind::Unary { operator, operand } if operator == "Minus" => is_test_type(operand),
        ExpressionKind::Literal(Literal::TypeName(name)) | ExpressionKind::Name { name } => {
            Some(type_from_name(name))
        }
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

impl Analyzer {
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
                    && let Some(canonical) = self
                        .globals
                        .get(alias)
                        .and_then(|symbol| canonical_host_member_type(&symbol.ty, exported_name))
                {
                    return canonical;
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
}

enum BracketDimensions {
    Absent,
    /// Every bracket group is `[]` (`u64::MAX`) or an integer literal, in order.
    Known(Vec<u64>),
    /// A dimension is an expression (`INTEGER[n]`). Callers keep the older shape.
    Expression,
}
