//! Symbols and scopes: declaring, looking up and recording names.

#![allow(clippy::wildcard_imports)]
use super::*;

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
    /// so the caller's argument stays alive for the whole call (0.7.md,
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
            module_level: self
                .globals
                .get(name)
                .is_some_and(|global| global.id == symbol.id),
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
                    || bn_types::dimensions_accept(expected_dimensions, actual_dimensions))
                    && self.compatible(expected, actual)
            }
            (
                Type::Vector {
                    element: expected,
                    dimensions: expected_dimensions,
                },
                Type::Pointer {
                    element: actual, ..
                },
            ) if bn_types::dimensions_accept(expected_dimensions, &[bn_types::Dimension::Open])
                && self.compatible(expected, actual) =>
            {
                true
            }
            _ => false,
        }
    }

    /// Whether a value of type `actual` may be stored in a place of type
    /// `expected`. A region serves as a vector only as the argument of an open
    /// parameter, which reads it where it is.
    pub(crate) fn storable(&self, expected: &Type, actual: &Type) -> bool {
        self.compatible(expected, actual)
            && match (expected, actual) {
                (Type::Vector { .. }, Type::Pointer { .. }) => false,
                (Type::Alternative(members), Type::Pointer { .. }) => {
                    members.iter().any(|member| self.storable(member, actual))
                }
                _ => true,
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
}
