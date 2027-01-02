// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The types that the analysis recorded, and their names in the IR.

#![allow(clippy::wildcard_imports)]
use super::*;

/// The type semantic analysis recorded for `expression`, by its node id.
pub(crate) fn expression_type(
    model: &SemanticModel,
    expression: &Expression,
) -> Result<Type, Diagnostic> {
    model
        .expression(expression.id)
        .map(|resolved| resolved.ty.clone())
        .ok_or_else(|| missing_type(expression.span))
}

/// The type of the declaration at `span`: a binding's symbol, or a
/// function's resolved return type reference.
pub(crate) fn type_at(model: &SemanticModel, span: Span) -> Result<Type, Diagnostic> {
    model
        .return_type(span)
        .cloned()
        .or_else(|| model.symbol_at(span).map(|symbol| symbol.ty.clone()))
        .ok_or_else(|| missing_type(span))
}

fn missing_type(span: Span) -> Diagnostic {
    ir_error("type information is missing for IR lowering", span)
}

pub(crate) fn named_or_void(reference: &TypeReference) -> Type {
    if reference.alternatives.is_empty() {
        Type::Named("VOID".into())
    } else {
        crate::semantic::type_from_reference(reference)
    }
}

pub(crate) fn is_namespace_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::TypeName(_)
            | Type::ImportedTypeName { .. }
            | Type::HostClock
            | Type::HostRandom
            | Type::HostConsole
            | Type::HostKeyboard
            | Type::HostFileSystem
            | Type::HostNet
            | Type::HostExec
            | Type::HostEnv
            | Type::HostConfig
            | Type::HostNativeHandle
            | Type::Module(_)
    )
}

pub(crate) fn is_numeric_type_name(name: &str) -> bool {
    matches!(
        name,
        "BYTE"
            | "INT8"
            | "INT16"
            | "INT32"
            | "INT64"
            | "INTEGER"
            | "UINT16"
            | "UINT32"
            | "UINT64"
            | "FLOAT32"
            | "FLOAT64"
            | "FLOAT"
            | "TIMESTAMP"
    )
}

pub(crate) fn display_type(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::TypeName(name) | Type::ImportedNamed { name, .. } => name.clone(),
        _ => format!("{ty:?}"),
    }
}

pub(crate) fn type_test_name(atom: &TypeAtom) -> String {
    // `POINTER TO Log.Logger` keeps the two pointer words spaced. A dot in
    // the element used to join the whole test (`POINTER.TO.Log.Logger`),
    // which `parse_pointer_is` does not read.
    if atom.name == "POINTER" && atom.parts.first().is_some_and(|part| part == "TO") {
        let element = join_type_parts(&atom.parts[1..]);
        return bn_catalog::fill("frontend", "msg.pointer_to", &[("element", &element)]);
    }
    let mut parts = Vec::with_capacity(atom.parts.len() + 1);
    parts.push(atom.name.clone());
    parts.extend(atom.parts.iter().cloned());
    join_type_parts(&parts)
}

/// Dots join a qualified name. Anything else, including `LeftBracket`, stays
/// spaced so a pointer test still spells `POINTER TO INTEGER LeftBracket 3
/// RightBracket`.
fn join_type_parts(parts: &[String]) -> String {
    let dotted = parts.iter().any(|part| part == "." || part == "Dot");
    let names: Vec<&str> = parts
        .iter()
        .filter(|part| *part != "." && *part != "Dot")
        .map(String::as_str)
        .collect();
    if dotted {
        names.join(".")
    } else {
        names.join(" ")
    }
}

/// `written` is `POINTER TO <element><suffix>`. `<element>` is replaced by
/// the identity lowering emits for an imported type (`Logger`, or
/// `#<module>.Logger`). The bracket suffix stays, so a length test is not
/// rewritten into a different length.
pub(crate) fn pointer_test_with_identity(written: &str, identity: &str) -> String {
    let Some(rest) = written.strip_prefix(bn_catalog::text("frontend", "msg.pointer_to_prefix"))
    else {
        return written.to_string();
    };
    let suffix_at = rest.find([' ', '[']).unwrap_or(rest.len());
    bn_catalog::fill(
        "frontend",
        "msg.pointer_to_suffix",
        &[("identity", &identity), ("suffix", &&rest[suffix_at..])],
    )
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
