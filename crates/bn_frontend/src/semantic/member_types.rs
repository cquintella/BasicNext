//! The type a member access resolves to, and the class relations it needs.

#![allow(clippy::wildcard_imports)]
use super::*;
use crate::diagnostic::DiagId;

struct ResolvedMember {
    ty: Type,
    is_instance_method: bool,
}

impl Analyzer {
    /// Resolves a `SUPER.Name(...)` call target: requires an ancestor instance
    /// method, rejecting fields (including `FUNCTION`-typed fields) per `0.7.md`
    /// (`SUPER`: "`SUPER.field` ... are static errors").
    pub(crate) fn member_type_super_method(
        &self,
        base: &str,
        name: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let resolved = self.lookup_member(&Type::Named(base.to_owned()), name, span)?;
        if !resolved.is_instance_method {
            return Err(error(
                DiagId::INVALID_SUPER,
                bn_catalog::fill("frontend", "msg.super_method_required", &[("name", &name)]),
                span,
            ));
        }
        Ok(resolved.ty)
    }

    /// Resolves a member read in call-target position (`obj.Method(...)`), where
    /// instance methods are valid callees.
    pub(crate) fn member_type_callable(
        &self,
        object: &Type,
        name: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        Ok(self.lookup_member(object, name, span)?.ty)
    }

    /// Resolves a member read in value position (`LET f = obj.field`): rejects
    /// instance methods per `0.7.md` ("Function values": no bound methods).
    pub(crate) fn member_type_value(
        &self,
        object: &Type,
        name: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let resolved = self.lookup_member(object, name, span)?;
        if resolved.is_instance_method {
            return Err(type_mismatch(
                bn_catalog::text("frontend", "msg.function_value_not_method"),
                bn_catalog::fill("frontend", "msg.instance_method_found", &[("name", &name)]),
                bn_catalog::text("frontend", "msg.member_access"),
                span,
            ));
        }
        Ok(resolved.ty)
    }

    #[allow(clippy::too_many_lines)] // Member lookup enumerates every accepted owner type.
    fn lookup_member(
        &self,
        object: &Type,
        name: &str,
        span: Span,
    ) -> Result<ResolvedMember, Diagnostic> {
        if object == &Type::Unknown {
            return Err(error(
                DiagId::UNRESOLVED_TYPE,
                "member receiver has no resolved type",
                span,
            ));
        }
        // `Get` and `Has` read the environment: only in `Start`. The error
        // codes are values, valid anywhere.
        if object == &Type::HostEnv && matches!(name, "Get" | "Has") {
            self.require_start(span)?;
        }
        if let Type::Module(module) = object {
            return self
                .module_exports
                .get(module)
                .and_then(|exports| exports.get(name))
                .cloned()
                .map(|ty| ResolvedMember {
                    ty,
                    is_instance_method: false,
                })
                .ok_or_else(|| name_not_found(name, "the exports of the imported module", span));
        }
        if let Type::ImportedNamed {
            module,
            name: imported_name,
        }
        | Type::ImportedTypeName {
            module,
            name: imported_name,
        } = object
        {
            let static_access = matches!(object, Type::ImportedTypeName { .. });
            let info = self.imported_types.get(&(*module, imported_name.clone()));
            let member = info.and_then(|info| info.members.get(name));
            let member = member.ok_or_else(|| {
                name_not_found(
                    name,
                    format!(
                        "the exported members of imported type '{}'",
                        display(object)
                    ),
                    span,
                )
            })?;
            if member.is_static != static_access {
                return Err(type_mismatch(
                    if static_access {
                        "STATIC member"
                    } else {
                        "instance member"
                    },
                    if static_access {
                        "instance access"
                    } else {
                        "type-name access"
                    },
                    "imported member access",
                    span,
                ));
            }
            if member.visibility == MemberVisibility::Protected {
                let owner = info
                    .and_then(|info| info.member_owners.get(name))
                    .map_or_else(
                        || format!("#{}.{imported_name}", module.0),
                        |(decl_module, decl_owner)| format!("#{}.{decl_owner}", decl_module.0),
                    );
                if !self.within_hierarchy_of(&owner) {
                    return Err(error(
                        DiagId::PROTECTED_ACCESS,
                        format!(
                            "member '{}.{name}' is PROTECTED: accessible only from the body of the declaring class or of a class that EXTENDS it",
                            display(object)
                        ),
                        span,
                    ));
                }
            }
            return Ok(ResolvedMember {
                ty: member.ty.clone(),
                is_instance_method: !member.is_static && member.kind == MemberKind::Method,
            });
        }
        let (owner, static_access) = match object {
            Type::HostClock => ("HOST.Clock", false),
            Type::HostRandom => ("HOST.Random", false),
            Type::HostConsole => ("HOST.Console", false),
            Type::HostKeyboard => (bn_catalog::keyboard::CAPABILITY, false),
            Type::HostFileSystem => ("HOST.FileSystem", false),
            Type::HostNet => ("HOST.Net", false),
            Type::HostExec => ("HOST.Exec", false),
            Type::HostEnv => ("HOST.Env", false),
            Type::HostConfig => (bn_types::HOST_CONFIG, false),
            Type::HostNativeHandle => (bn_types::HOST_NATIVE_HANDLE, false),
            Type::Named(owner) => (owner.as_str(), false),
            Type::TypeName(owner) => (owner.as_str(), true),
            // An alternative is not narrowed here: `b.n` with `b AS Box OR NULL`
            // is a static mismatch even when every arm has `n` (0.7.md, "`IS` narrowing").
            Type::Alternative(_) => {
                return Err(type_mismatch(
                    bn_catalog::text("frontend", "msg.narrowed_value"),
                    display(object),
                    format!("member '{name}'"),
                    span,
                ));
            }
            _ => {
                return Err(type_mismatch(
                    "type with requested member",
                    format!("{} without '{name}'", display(object)),
                    "member access",
                    span,
                ));
            }
        };
        let member = self
            .members
            .get(owner)
            .and_then(|members| members.get(name))
            .ok_or_else(|| name_not_found(name, format!("the members of type '{owner}'"), span))?;
        if member.is_static != static_access {
            return Err(type_mismatch(
                if static_access {
                    "STATIC member"
                } else {
                    "instance member"
                },
                if static_access {
                    "instance access"
                } else {
                    "type-name access"
                },
                format!("member '{owner}.{name}' access"),
                span,
            ));
        }
        if member.visibility == MemberVisibility::Private
            && self.current_class.as_deref() != Some(owner)
        {
            return Err(error(
                DiagId::PRIVATE_ACCESS,
                format!("member '{owner}.{name}' is PRIVATE"),
                span,
            ));
        }
        if member.visibility == MemberVisibility::Protected && !self.within_hierarchy_of(owner) {
            return Err(error(
                DiagId::PROTECTED_ACCESS,
                format!(
                    "member '{owner}.{name}' is PROTECTED: accessible only from the body of the declaring class or of a class that EXTENDS it"
                ),
                span,
            ));
        }
        Ok(ResolvedMember {
            ty: member.ty.clone(),
            is_instance_method: !member.is_static && member.kind == MemberKind::Method,
        })
    }

    pub(crate) fn direct_base(&self, span: Span) -> Result<String, Diagnostic> {
        let class = self.current_class.as_deref().ok_or_else(|| {
            error(
                DiagId::INVALID_SUPER,
                "SUPER is valid only in a derived CLASS",
                span,
            )
        })?;
        self.class_model.bases.get(class).cloned().ok_or_else(|| {
            error(
                DiagId::INVALID_SUPER,
                "SUPER is valid only in a derived CLASS",
                span,
            )
        })
    }

    /// True when the code being analysed is the body of `owner` or of a class
    /// that (transitively) `EXTENDS` it — the `PROTECTED` access set (0.5.2 O3).
    pub(crate) fn within_hierarchy_of(&self, owner: &str) -> bool {
        let Some(current) = self.current_class.as_deref() else {
            return false;
        };
        self.class_model.ancestors(current).contains(&owner)
    }

    /// The expression resolved for node `id`.
    pub(crate) fn resolved(&self, id: ExprId) -> Option<&ResolvedExpression> {
        self.expression_index
            .get(&id)
            .and_then(|&index| self.expressions.get(index))
    }

    /// The expression resolved for node `id`, to update in place.
    pub(crate) fn resolved_mut(&mut self, id: ExprId) -> Option<&mut ResolvedExpression> {
        self.expression_index
            .get(&id)
            .and_then(|&index| self.expressions.get_mut(index))
    }
}
