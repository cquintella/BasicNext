#![allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn is_class_type(module: &Module, ty: &Type) -> bool {
    let Some(name) = class_name(ty) else {
        return false;
    };
    !is_struct_type(module, ty)
        && module
            .function_of_kind(FunctionKind::FieldInit, &name)
            .is_some()
}

/// A `NEW T[n]` region: counted by the ARC core like a class instance. The
/// fat pointer's data begins `REGION_HEADER_BYTES` past the allocation base,
/// whose header holds the core id at `+8`, as an object's does. Native libraries
/// read the id there, so the header has the same size for every element type.
pub(crate) fn is_region_type(ty: &Type) -> bool {
    matches!(ty, Type::Pointer { .. })
}

pub(crate) const REGION_HEADER_BYTES: u64 = 16;

pub(crate) fn class_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) => Some(name.clone()),
        Type::ImportedNamed { module, name } => Some(format!("#{}.{name}", module.0)),
        Type::Alternative(alternatives)
            if alternatives.len() == 2
                && alternatives.iter().any(|item| matches!(item, Type::Null)) =>
        {
            alternatives.iter().find_map(|item| match item {
                Type::Named(name) => Some(name.clone()),
                Type::ImportedNamed { module, name } => Some(format!("#{}.{name}", module.0)),
                _ => None,
            })
        }
        _ => None,
    }
}
