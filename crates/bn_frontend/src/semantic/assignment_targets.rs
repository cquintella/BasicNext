//! Assignment targets: the names a statement may write and the parameters it may not.

#![allow(clippy::wildcard_imports)]
use super::*;

impl Analyzer {
    /// Checks a write target and returns the type it stores (a local's
    /// declared type). It leaves the target's narrowing alone: the value is
    /// analyzed first, and the caller ends the narrowing after the write
    /// (0.7.md, "`IS` narrowing": "from that point").
    pub(crate) fn assignment_target(
        &mut self,
        expression: &Expression,
        locals: &mut HashMap<String, Symbol>,
    ) -> Result<Type, Diagnostic> {
        match &expression.kind {
            ExpressionKind::Name { name } => {
                let symbol = self
                    .lookup(name, locals)
                    .cloned()
                    .ok_or_else(|| undefined_name(name, "assignment target", expression.span))?;
                if symbol.constant {
                    let found = if symbol.parameter {
                        format!("parameter '{name}' (parameters are constant)")
                    } else if self.is_tested_name(&symbol) {
                        bn_catalog::fill("frontend", "msg.tested_name_constant", &[("name", name)])
                    } else {
                        format!("CONST '{name}'")
                    };
                    return Err(type_mismatch(
                        "mutable binding",
                        found,
                        "assignment target",
                        expression.span,
                    ));
                }
                self.record_expression(
                    expression.id,
                    expression.span,
                    &symbol.declared_ty,
                    Some(symbol.id),
                );
                Ok(symbol.declared_ty)
            }
            ExpressionKind::Member { object, name } => {
                self.reject_parameter_component(object, expression, locals)?;
                let ty = self.expression(expression, locals)?;
                let object_type = self.expression(object, locals)?;
                if !self.member_mutable(&object_type, name) {
                    return Err(type_mismatch(
                        "assignable field",
                        format!("non-assignable member '{name}'"),
                        "member assignment",
                        expression.span,
                    ));
                }
                Ok(ty)
            }
            ExpressionKind::Index { object, .. } if matches!(object.kind, ExpressionKind::HostCapability { ref name } if name == "Args") => {
                Err(type_mismatch(
                    "mutable value",
                    "HOST.Args entry",
                    "HOST.Args assignment",
                    expression.span,
                ))
            }
            ExpressionKind::Index { object, .. } => {
                self.reject_parameter_component(object, expression, locals)?;
                let object_type = self.expression(object, locals)?;
                if object_type == Type::String {
                    return Err(type_mismatch(
                        "mutable indexed value",
                        "STRING index",
                        "indexed assignment",
                        expression.span,
                    ));
                }
                self.expression(expression, locals)
            }
            _ => Err(type_mismatch(
                "mutable assignment target",
                "non-mutable value",
                "assignment",
                expression.span,
            )),
        }
    }

    /// A write into `container` (a field or element store) that lands inside a
    /// parameter's own value is `TYPE_MISMATCH` (0.7.md, "Parameter
    /// immutability and place mutation"): the path from the parameter to the
    /// target crosses only value types (`STRUCT`, fixed or open vectors). A
    /// path through an object or a pointer region writes to the heap and stays
    /// allowed.
    fn reject_parameter_component(
        &mut self,
        container: &Expression,
        target: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<(), Diagnostic> {
        match self.parameter_owning(container, locals)? {
            Some(name) => Err(type_mismatch(
                bn_catalog::text("frontend", "msg.mutable_binding"),
                bn_catalog::fill("frontend", "msg.parameter_component", &[("name", &name)]),
                bn_catalog::text("frontend", "msg.assignment_target"),
                target.span,
            )),
            None => Ok(()),
        }
    }

    /// The parameter whose value storage holds `container`, if every step from
    /// the parameter to it is a value type.
    fn parameter_owning(
        &mut self,
        container: &Expression,
        locals: &HashMap<String, Symbol>,
    ) -> Result<Option<String>, Diagnostic> {
        let container_type = self.expression(container, locals)?;
        let is_value = matches!(container_type, Type::Vector { .. })
            || self.struct_field_list(&container_type).is_some();
        if !is_value {
            return Ok(None);
        }
        match &container.kind {
            ExpressionKind::Name { name } => Ok(self
                .lookup(name, locals)
                .filter(|symbol| symbol.parameter)
                .map(|_| name.clone())),
            ExpressionKind::Member { object, .. } | ExpressionKind::Index { object, .. } => {
                self.parameter_owning(object, locals)
            }
            _ => Ok(None),
        }
    }
}
