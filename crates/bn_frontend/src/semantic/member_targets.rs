//! Member access targets and the pointer, host-capability and member-name rules that go with them.

#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn host_capability_type(name: &str, span: Span) -> Result<Type, Diagnostic> {
    match crate::host_spec::capability(name) {
        Some(crate::host_spec::Capability::Args) => Ok(Type::HostArgs),
        Some(crate::host_spec::Capability::Console) => Ok(Type::HostConsole),
        Some(crate::host_spec::Capability::Keyboard) => Ok(Type::HostKeyboard),
        Some(crate::host_spec::Capability::Clock) => Ok(Type::HostClock),
        Some(crate::host_spec::Capability::Random) => Ok(Type::HostRandom),
        Some(crate::host_spec::Capability::FileSystem) => Ok(Type::HostFileSystem),
        Some(crate::host_spec::Capability::Net) => Ok(Type::HostNet),
        Some(crate::host_spec::Capability::Exec) => Ok(Type::HostExec),
        Some(crate::host_spec::Capability::Env) => Ok(Type::HostEnv),
        Some(crate::host_spec::Capability::Config) => Ok(Type::HostConfig),
        Some(crate::host_spec::Capability::NativeHandle) => Ok(Type::HostNativeHandle),
        Some(crate::host_spec::Capability::NumProcs) => Ok(Type::Function {
            parameters: Vec::new(),
            return_type: Box::new(Type::Alternative(vec![
                Type::Integer(IntegerType::Int32),
                Type::Named("Error".into()),
            ])),
        }),
        None if name == "Main" => Err(undefined_name(
            "HOST.Main",
            "withdrawn host capability; use HOST.Args",
            span,
        )),
        None => Err(undefined_name(
            format!("HOST.{name}"),
            "host capability lookup",
            span,
        )),
    }
}

impl Analyzer {
    /// `HOST_START_SCOPE` unless the statements being checked are the body
    /// of `Start` (0.7.md, "Host capabilities").
    pub(crate) fn require_start(&self, span: Span) -> Result<(), Diagnostic> {
        if self.in_start {
            Ok(())
        } else {
            Err(error(
                crate::diagnostic::DiagId::HOST_START_SCOPE,
                bn_catalog::text("frontend", "msg.host_start_scope"),
                span,
            ))
        }
    }
}

pub(crate) fn member_target(object: &Type, name: &str) -> Option<MemberTarget> {
    crate::stack::guarded(|| member_target_unguarded(object, name))
}

fn member_target_unguarded(object: &Type, name: &str) -> Option<MemberTarget> {
    let host_capability = match object {
        Type::HostClock => Some(crate::host_spec::Capability::Clock),
        Type::HostRandom => Some(crate::host_spec::Capability::Random),
        Type::HostFileSystem => Some(crate::host_spec::Capability::FileSystem),
        Type::HostNet => Some(crate::host_spec::Capability::Net),
        Type::HostExec => Some(crate::host_spec::Capability::Exec),
        Type::HostEnv => Some(crate::host_spec::Capability::Env),
        Type::HostConfig => Some(crate::host_spec::Capability::Config),
        Type::HostNativeHandle => Some(crate::host_spec::Capability::NativeHandle),
        Type::HostConsole => Some(crate::host_spec::Capability::Console),
        Type::HostKeyboard => Some(crate::host_spec::Capability::Keyboard),
        _ => None,
    };
    if let Some(capability) = host_capability {
        return Some(MemberTarget {
            module: None,
            owner: Some(capability.owner().into()),
            name: name.into(),
        });
    }
    match object {
        Type::Module(module) => Some(MemberTarget {
            module: Some(*module),
            owner: None,
            name: name.into(),
        }),
        Type::Named(owner) | Type::TypeName(owner) => Some(MemberTarget {
            module: None,
            owner: Some(owner.clone()),
            name: name.into(),
        }),
        Type::ImportedNamed {
            module,
            name: owner,
        }
        | Type::ImportedTypeName {
            module,
            name: owner,
        } => Some(MemberTarget {
            module: Some(*module),
            owner: Some(owner.clone()),
            name: name.into(),
        }),
        Type::Alternative(types) => {
            let mut targets = types.iter().filter_map(|ty| member_target(ty, name));
            let target = targets.next()?;
            targets.all(|other| other == target).then_some(target)
        }
        _ => None,
    }
}

pub(crate) fn constructor_target(ty: &Type) -> Option<MemberTarget> {
    match ty {
        Type::Named(owner) => Some(MemberTarget {
            module: None,
            owner: Some(owner.clone()),
            name: "CONSTRUCTOR".into(),
        }),
        Type::ImportedNamed {
            module,
            name: owner,
        } => Some(MemberTarget {
            module: Some(*module),
            owner: Some(owner.clone()),
            name: "CONSTRUCTOR".into(),
        }),
        Type::Pointer { .. } => Some(MemberTarget {
            module: None,
            owner: None,
            name: "NEW".into(),
        }),
        _ => None,
    }
}

pub(crate) fn valid_pointer_parts(parts: &[String]) -> bool {
    if parts.len() < 2 || parts[0] != "TO" {
        return false;
    }
    let shape = parts
        .iter()
        .position(|part| part == "LeftBracket")
        .unwrap_or(parts.len());
    let element = pointer_element_type(&parts[..shape]);
    if !super::vector_shapes::makes_region(&element) && !matches!(element, Type::Named(_)) {
        return false;
    }
    match &parts[shape..] {
        [] => true,
        [open, close] => open == "LeftBracket" && close == "RightBracket",
        [open, length, close] => {
            open == "LeftBracket" && parse_integer(length).is_some() && close == "RightBracket"
        }
        _ => false,
    }
}

pub(crate) fn validate_member_names(statements: &[Statement]) -> Result<(), Diagnostic> {
    let mut names = std::collections::HashSet::new();
    for statement in statements {
        let (name, span) = match statement {
            Statement::Binding { name, span, .. }
            | Statement::MemberFunction { name, span, .. } => (name, *span),
            _ => continue,
        };
        if !names.insert(name) {
            return Err(duplicate_name(name, span));
        }
    }
    Ok(())
}
