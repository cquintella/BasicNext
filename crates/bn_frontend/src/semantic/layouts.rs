//! Sizes and layouts of types (`SIZEOF`, records and vectors).

#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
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
            // an interface vector and `Error[2]` need `=` (0.7.md, defaults).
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
    /// no `SIZEOF` (0.7.md). A vector of those is unsized too.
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
        members.sort_by_key(|member| member.span.start().offset);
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
