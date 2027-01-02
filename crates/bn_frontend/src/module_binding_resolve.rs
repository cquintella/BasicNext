// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Resolves a `binding 2` descriptor against its `.bn` module AST:
//! - discovers native handle types from `EXTENDS HOST.NativeHandle` and derives
//!   their destroy symbols (with `destroy` overrides);
//! - derives each bodyless native member's receiver, parameter shapes, result
//!   convention and default C symbol (with `symbol`, `stop`, and `native`
//!   overrides cross-checked against the BN signature);
//! - rejects extra or mismatched descriptor records;
//! - computes the canonical `bn-interface-3` SHA-256 hash.

use std::collections::{BTreeMap, BTreeSet};

use bn_ir::binding::{
    AbiType, BindingTable, HandleBinding, MemberBinding, NativeBinding, Receiver, ResultConvention,
    ResultFlags, compute_interface_hash, default_destroy_symbol, default_member_symbol,
    typed_overload_declared_parameters, typed_overload_declared_result,
};

use crate::ast::{
    DeclarationKind, ExpressionKind, FunctionSignature, Item, Literal, Parameter, Program,
    Statement, TypeAtom, TypeReference,
};

/// Resolves `raw` against `program`, returning a fully populated [`BindingTable`]
/// with derived handles, members, and `interface_hash`.
///
/// # Errors
///
/// Returns a catalog-formatted detail string on any mismatch between the
/// descriptor and the module's declarations.
pub(crate) fn resolve_module_binding(
    program: &Program,
    mut raw: BindingTable,
) -> Result<BindingTable, String> {
    let context = ModuleContext::from_program(program);
    let mut resolved = BindingTable {
        version: raw.version,
        abi: raw.abi,
        archive: raw.archive.clone(),
        link: raw.link.clone(),
        handles: BTreeMap::new(),
        members: BTreeMap::new(),
        symbol_overrides: BTreeMap::new(),
        destroy_overrides: BTreeMap::new(),
        stop_overrides: BTreeMap::new(),
        interface_hash: None,
        uses: raw.uses.clone(),
    };

    for class in &context.native_handle_classes {
        let destructor = raw
            .destroy_overrides
            .remove(class)
            .unwrap_or_else(|| default_destroy_symbol(&raw.archive, class));
        resolved
            .handles
            .insert(class.clone(), HandleBinding::Arc { destructor });
    }
    if let Some((extra_class, _)) = raw.destroy_overrides.iter().next() {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.extra_destroy",
            &[("class", extra_class)],
        ));
    }

    for item in &program.items {
        let Item::Declaration {
            kind,
            name,
            bodyless,
            signature,
            statements,
            ..
        } = item
        else {
            continue;
        };
        match kind {
            DeclarationKind::Function => {
                resolve_free_function(
                    &context,
                    &mut raw,
                    &mut resolved,
                    name,
                    *bodyless,
                    signature.as_ref(),
                )?;
            }
            DeclarationKind::Class => {
                resolve_class_members(&context, &mut raw, &mut resolved, name, statements)?;
            }
            DeclarationKind::Struct | DeclarationKind::Interface => {}
        }
    }

    if let Some((extra, _)) = raw.symbol_overrides.iter().next() {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.extra_member",
            &[("name", extra)],
        ));
    }
    if let Some((extra, _)) = raw.stop_overrides.iter().next() {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.extra_member",
            &[("name", extra)],
        ));
    }
    populate_typed_overloads(program, raw.members, &mut resolved.members)?;

    resolved.interface_hash = Some(compute_interface_hash(
        &resolved,
        &context.exported_constants,
    ));
    Ok(resolved)
}

fn populate_typed_overloads(
    program: &Program,
    members: BTreeMap<String, MemberBinding>,
    resolved_members: &mut BTreeMap<String, MemberBinding>,
) -> Result<(), String> {
    for (member, binding) in members {
        if !is_declared_typed_overload(program, &member) {
            return Err(bn_catalog::fill(
                "modules",
                "binding.error.extra_member",
                &[("name", &member)],
            ));
        }
        let binding = match binding {
            MemberBinding::Native(mut native) => {
                if native.declared_parameters.is_empty() {
                    native.declared_parameters =
                        typed_overload_declared_parameters(&member, &native.parameters);
                }
                if native.declared_result.is_empty() {
                    native.declared_result = typed_overload_declared_result(&member, native.result);
                }
                MemberBinding::Native(native)
            }
            MemberBinding::Body => MemberBinding::Body,
        };
        resolved_members.insert(member, binding);
    }
    Ok(())
}

fn resolve_free_function(
    context: &ModuleContext,
    raw: &mut BindingTable,
    resolved: &mut BindingTable,
    name: &str,
    bodyless: bool,
    signature: Option<&FunctionSignature>,
) -> Result<(), String> {
    if !bodyless {
        reject_body_overrides(raw, name)?;
        resolved
            .members
            .insert(name.to_owned(), MemberBinding::Body);
        return Ok(());
    }
    let Some(signature) = signature else {
        return Ok(());
    };
    let binding = derive_member_binding(
        context,
        raw,
        name,
        None,
        name,
        Receiver::Static,
        &signature.parameters,
        Some(&signature.return_type),
    )?;
    resolved
        .members
        .insert(name.to_owned(), MemberBinding::Native(binding));
    Ok(())
}

fn resolve_class_members(
    context: &ModuleContext,
    raw: &mut BindingTable,
    resolved: &mut BindingTable,
    class_name: &str,
    statements: &[Statement],
) -> Result<(), String> {
    for statement in statements {
        let Statement::MemberFunction {
            name: member_name,
            is_static,
            parameters,
            signature,
            body,
            ..
        } = statement
        else {
            continue;
        };
        let key = format!("{class_name}.{member_name}");
        let is_native = member_name != "DESTRUCTOR"
            && body
                .as_ref()
                .is_none_or(|block| block.statements.is_empty());
        if !is_native {
            reject_body_overrides(raw, &key)?;
            resolved.members.insert(key, MemberBinding::Body);
            continue;
        }
        let is_constructor = member_name == "CONSTRUCTOR";
        let receiver = if *is_static || is_constructor {
            Receiver::Static
        } else {
            Receiver::Instance
        };
        let params = signature
            .as_ref()
            .map_or(parameters.as_slice(), |sig| sig.parameters.as_slice());
        let return_type = signature.as_ref().map(|sig| &sig.return_type);
        let binding = derive_member_binding(
            context,
            raw,
            &key,
            Some(class_name),
            member_name,
            receiver,
            params,
            return_type,
        )?;
        resolved.members.insert(key, MemberBinding::Native(binding));
    }
    Ok(())
}

fn reject_body_overrides(raw: &BindingTable, member: &str) -> Result<(), String> {
    if raw.symbol_overrides.contains_key(member)
        || raw.stop_overrides.contains_key(member)
        || raw.members.contains_key(member)
    {
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.body_override",
            &[("name", &member)],
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn derive_member_binding(
    context: &ModuleContext,
    raw: &mut BindingTable,
    member_key: &str,
    class_name: Option<&str>,
    member_name: &str,
    receiver: Receiver,
    parameters: &[Parameter],
    return_type: Option<&TypeReference>,
) -> Result<NativeBinding, String> {
    let symbol = raw
        .symbol_overrides
        .remove(member_key)
        .unwrap_or_else(|| default_member_symbol(&raw.archive, class_name, member_name));
    // A `stop` record, with or without diagnostics, makes the failures stop.
    let stop_record = raw.stop_overrides.remove(member_key);
    let has_stops = stop_record.is_some();
    let stops = stop_record.unwrap_or_default();
    let derived_params = parameters
        .iter()
        .map(|param| derive_param_type(context, &param.type_ref))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|detail| {
            bn_catalog::fill(
                "modules",
                "binding.error.unsupported_signature",
                &[("member", &member_key), ("detail", &detail)],
            )
        })?;
    let declared_parameters = parameters
        .iter()
        .zip(&derived_params)
        .map(|(param, abi)| derive_declared_param(&param.type_ref, *abi))
        .collect();
    let (derived_result, declared_result) =
        derive_result_convention(context, return_type, has_stops).map_err(|detail| {
            bn_catalog::fill(
                "modules",
                "binding.error.unsupported_signature",
                &[("member", &member_key), ("detail", &detail)],
            )
        })?;
    let derived = NativeBinding {
        symbol,
        parameters: derived_params,
        result: derived_result,
        receiver,
        stops,
        declared_parameters,
        declared_result,
    };
    if let Some(MemberBinding::Native(mut explicit)) = raw.members.remove(member_key) {
        verify_override_compatibility(member_key, &derived, &explicit)?;
        if explicit.declared_parameters.is_empty() {
            explicit.declared_parameters = derived.declared_parameters;
        }
        if explicit.declared_result.is_empty() {
            explicit.declared_result = derived.declared_result;
        }
        return Ok(explicit);
    }
    Ok(derived)
}

fn verify_override_compatibility(
    member_key: &str,
    derived: &NativeBinding,
    explicit: &NativeBinding,
) -> Result<(), String> {
    if derived.receiver != explicit.receiver {
        let detail = bn_catalog::text("modules", "binding.detail.receiver");
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.shape_mismatch",
            &[("member", &member_key), ("detail", &detail)],
        ));
    }
    if derived.parameters.len() != explicit.parameters.len() {
        let detail = bn_catalog::text("modules", "binding.detail.param_count");
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.shape_mismatch",
            &[("member", &member_key), ("detail", &detail)],
        ));
    }
    for (expected, actual) in derived.parameters.iter().zip(&explicit.parameters) {
        if !abi_types_compatible(*expected, *actual) {
            let detail = format!("{} != {}", actual.word(), expected.word());
            return Err(bn_catalog::fill(
                "modules",
                "binding.error.shape_mismatch",
                &[("member", &member_key), ("detail", &detail)],
            ));
        }
    }
    if !result_conventions_compatible(derived.result, explicit.result) {
        let detail = bn_catalog::text("modules", "binding.detail.result");
        return Err(bn_catalog::fill(
            "modules",
            "binding.error.shape_mismatch",
            &[("member", &member_key), ("detail", &detail)],
        ));
    }
    Ok(())
}

fn abi_types_compatible(derived: AbiType, explicit: AbiType) -> bool {
    derived == explicit
        || matches!(
            (derived, explicit),
            (
                AbiType::Int32 | AbiType::Int64,
                AbiType::Int32 | AbiType::Int64
            )
        )
}

fn result_conventions_compatible(derived: ResultConvention, explicit: ResultConvention) -> bool {
    match (derived, explicit) {
        (ResultConvention::Void, ResultConvention::Void)
        | (ResultConvention::VoidOrError, ResultConvention::VoidOrError)
        | (ResultConvention::VoidOrStop, ResultConvention::VoidOrStop)
        | (ResultConvention::ErrorOrNa, ResultConvention::ErrorOrNa) => true,
        (
            ResultConvention::Value(d),
            ResultConvention::Value(e) | ResultConvention::ValueOrStop(e),
        )
        | (ResultConvention::ValueOrStop(d), ResultConvention::ValueOrStop(e))
        | (ResultConvention::ValueOrError(d), ResultConvention::ValueOrError(e))
        | (ResultConvention::ValueOrNa(d), ResultConvention::ValueOrNa(e))
        | (ResultConvention::ValueOrNaOrError(d), ResultConvention::ValueOrNaOrError(e)) => {
            abi_types_compatible(d, e)
        }
        _ => false,
    }
}

struct ModuleContext {
    native_handle_classes: BTreeSet<String>,
    structs: BTreeSet<String>,
    host_aliases: BTreeMap<String, String>,
    module_imports: BTreeMap<String, String>,
    exported_constants: Vec<(String, String, String)>,
}

impl ModuleContext {
    fn from_program(program: &Program) -> Self {
        let mut host_aliases = BTreeMap::new();
        let mut module_imports = BTreeMap::new();
        let mut native_handle_aliases = BTreeSet::new();
        let mut structs = BTreeSet::new();
        let mut native_handle_classes = BTreeSet::new();
        let mut exported_constants = Vec::new();
        let host_word = bn_catalog::text("frontend", "msg.host_3");

        for item in &program.items {
            match item {
                Item::Import { path, alias, .. } if path.len() == 2 && path[0] == host_word => {
                    let qualified = format!("{}.{}", path[0], path[1]);
                    if qualified == bn_types::HOST_NATIVE_HANDLE {
                        native_handle_aliases.insert(alias.clone());
                    }
                    host_aliases.insert(alias.clone(), qualified);
                }
                Item::Import { path, alias, .. } if !path.is_empty() => {
                    module_imports.insert(alias.clone(), path.join("."));
                }
                Item::Constant {
                    exported: true,
                    name,
                    type_ref,
                    initializer,
                    ..
                } => {
                    exported_constants.push((
                        name.clone(),
                        canonical_const_type(type_ref),
                        canonical_const_value(initializer),
                    ));
                }
                Item::Declaration {
                    kind: DeclarationKind::Struct,
                    name,
                    ..
                } => {
                    structs.insert(name.clone());
                }
                Item::Declaration {
                    kind: DeclarationKind::Class,
                    name,
                    base_class: Some(base),
                    ..
                } if base.alternatives.len() == 1 => {
                    let base_name = atom_qualified_name(&base.alternatives[0]);
                    if base_name == bn_types::HOST_NATIVE_HANDLE
                        || native_handle_aliases.contains(&base_name)
                    {
                        native_handle_classes.insert(name.clone());
                    }
                }
                _ => {}
            }
        }
        Self {
            native_handle_classes,
            structs,
            host_aliases,
            module_imports,
            exported_constants,
        }
    }

    fn resolve_host_member(&self, qualified: &str) -> Option<(String, String)> {
        let (alias, member) = qualified.split_once('.')?;
        let host = self.host_aliases.get(alias)?;
        Some((host.clone(), member.to_owned()))
    }

    fn qualify_type(&self, ty: &str) -> String {
        match ty.split_once('.') {
            Some((alias, name)) => self
                .module_imports
                .get(alias)
                .map_or_else(|| ty.to_owned(), |module| format!("{module}.{name}")),
            None => self
                .module_imports
                .get(ty)
                .cloned()
                .unwrap_or_else(|| ty.to_owned()),
        }
    }
}

fn atom_qualified_name(atom: &TypeAtom) -> String {
    let mut name = atom.name.clone();
    let mut parts = atom.parts.iter();
    while matches!(parts.next(), Some(part) if part == "Dot") {
        let Some(part) = parts.next() else { break };
        name.push('.');
        name.push_str(part);
    }
    name
}

fn canonical_const_type(type_ref: &TypeReference) -> String {
    let Some(atom) = type_ref.alternatives.first() else {
        return String::new();
    };
    match atom.name.as_str() {
        "INTEGER" => "INT32".to_owned(),
        "FLOAT" => "FLOAT64".to_owned(),
        other => other.to_owned(),
    }
}

fn canonical_const_value(initializer: &crate::ast::Expression) -> String {
    match &initializer.kind {
        ExpressionKind::Literal(
            Literal::Integer(v) | Literal::Float(v) | Literal::Special(v) | Literal::String(v),
        ) => v.clone(),
        ExpressionKind::Literal(Literal::Boolean(b)) => {
            if *b { "TRUE" } else { "FALSE" }.to_owned()
        }
        ExpressionKind::Literal(Literal::Null) => "NULL".to_owned(),
        ExpressionKind::Literal(Literal::NotAvailable) => "NA".to_owned(),
        ExpressionKind::Literal(Literal::EndOfFile) => "EOF".to_owned(),
        _ => String::new(),
    }
}

fn derive_param_type(context: &ModuleContext, type_ref: &TypeReference) -> Result<AbiType, String> {
    if type_ref
        .alternatives
        .first()
        .is_some_and(|a| a.name == "FUNCTION")
    {
        return Ok(AbiType::Callback);
    }
    if type_ref.alternatives.len() == 2
        && type_ref.alternatives.iter().any(|a| a.name == "STRING")
        && type_ref.alternatives.iter().any(|a| a.name == "NULL")
    {
        return Ok(AbiType::String);
    }
    if type_ref.alternatives.len() != 1 {
        return Err(bn_catalog::text("modules", "binding.detail.alt_param").to_owned());
    }
    Ok(derive_atom_type(context, &type_ref.alternatives[0], false))
}

fn derive_result_convention(
    context: &ModuleContext,
    return_type: Option<&TypeReference>,
    has_stops: bool,
) -> Result<(ResultConvention, String), String> {
    let Some(return_type) = return_type else {
        let result = if has_stops {
            ResultConvention::ValueOrStop(AbiType::Handle)
        } else {
            ResultConvention::Value(AbiType::Handle)
        };
        return Ok((result, String::new()));
    };
    let mut has_error = false;
    let mut has_na = false;
    let mut has_void = false;
    let mut payload: Option<&TypeAtom> = None;
    for atom in &return_type.alternatives {
        match atom.name.as_str() {
            "Error" => has_error = true,
            "NA" => has_na = true,
            "VOID" => has_void = true,
            _ => {
                if payload.is_some() {
                    return Err(
                        bn_catalog::text("modules", "binding.detail.multi_payload").to_owned()
                    );
                }
                payload = Some(atom);
            }
        }
    }
    if has_void {
        return match (has_error, has_na, has_stops) {
            (false, false, false) => Ok((ResultConvention::Void, String::new())),
            (true, false, false) => Ok((ResultConvention::VoidOrError, String::new())),
            (false, false, true) => Ok((ResultConvention::VoidOrStop, String::new())),
            _ => Err(bn_catalog::text("modules", "binding.detail.void_alt").to_owned()),
        };
    }
    if payload.is_none() {
        if has_error && has_na && !has_stops {
            return Ok((ResultConvention::ErrorOrNa, String::new()));
        }
        return Err(bn_catalog::text("modules", "binding.detail.empty_return").to_owned());
    }
    let atom = payload.expect("payload checked");
    // ABI 0 fallible/NA integer results cross as i64.
    let widen_int_for_out = has_error || has_na || has_stops;
    let abi = derive_atom_type(context, atom, widen_int_for_out);
    if matches!(abi, AbiType::Struct | AbiType::Vector | AbiType::Region) {
        return Err(bn_catalog::text("modules", "binding.detail.non_returnable").to_owned());
    }
    // `FLOAT32` crosses as `f64`, but its `OR NA` value has another layout.
    let na_payload = abi.may_be_na_without_error() && atom.name != "FLOAT32";
    if has_na && !has_error && !na_payload {
        return Err(bn_catalog::text("modules", "binding.detail.na_payload").to_owned());
    }
    let declared = match abi {
        AbiType::Int32 | AbiType::Int64 | AbiType::Float64 => atom.name.clone(),
        AbiType::Handle => context.qualify_type(&atom_qualified_name(atom)),
        _ => String::new(),
    };
    let convention = ResultConvention::from_flags(
        abi,
        ResultFlags {
            has_na,
            has_error,
            has_stops,
        },
    )
    .ok_or_else(|| bn_catalog::text("modules", "binding.detail.stop_alt").to_owned())?;
    Ok((convention, declared))
}

fn derive_declared_param(type_ref: &TypeReference, abi: AbiType) -> String {
    let Some(atom) = type_ref.alternatives.first() else {
        return String::new();
    };
    match abi {
        AbiType::Vector | AbiType::Struct => atom.name.clone(),
        AbiType::Callback => "FUNCTION()".to_owned(),
        AbiType::Region if atom.name == "POINTER" => {
            if atom.parts.first().is_some_and(|part| part == "TO") {
                atom.parts.get(1).cloned().unwrap_or_default()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn derive_atom_type(context: &ModuleContext, atom: &TypeAtom, widen_int: bool) -> AbiType {
    if atom.name == "POINTER" {
        return AbiType::Region;
    }
    if atom.name == "FUNCTION" {
        return AbiType::Callback;
    }
    if !atom.dimensions.is_empty() || atom.parts.iter().any(|p| p == "LeftBracket") {
        return AbiType::Vector;
    }
    match atom.name.as_str() {
        "INTEGER" | "INT32" | "DATE" | "TIME" => {
            if widen_int {
                AbiType::Int64
            } else {
                AbiType::Int32
            }
        }
        "INT64" | "TIMESTAMP" | "BYTE" | "INT8" | "INT16" | "UINT16" | "UINT32" | "UINT64" => {
            AbiType::Int64
        }
        "FLOAT" | "FLOAT64" | "FLOAT32" => AbiType::Float64,
        "BOOLEAN" => AbiType::Boolean,
        "STRING" => AbiType::String,
        _ => {
            let qualified = atom_qualified_name(atom);
            let net_owner = bn_capability::Capability::Net.name();
            if let Some((host, member)) = context.resolve_host_member(&qualified)
                && host == net_owner
            {
                match member.as_str() {
                    "Endpoint" => return AbiType::Endpoint,
                    "CIDR" => return AbiType::Cidr,
                    "Address" => return AbiType::Address,
                    _ => {}
                }
            }
            match qualified.as_str() {
                "ENDPOINT" => return AbiType::Endpoint,
                "CIDR" => return AbiType::Cidr,
                "ADDRESS" => return AbiType::Address,
                _ => {}
            }
            if context.structs.contains(&qualified) {
                return AbiType::Struct;
            }
            AbiType::Handle
        }
    }
}

fn is_declared_typed_overload(program: &Program, member: &str) -> bool {
    let (class, name) = member
        .split_once('.')
        .map_or((None, member), |(class, name)| (Some(class), name));
    let Some(public) = bn_types::typed_member_public_name(name) else {
        return false;
    };
    program.items.iter().any(|item| {
        match (class, item) {
        (
            None,
            Item::Declaration {
                kind: DeclarationKind::Function,
                name: decl,
                ..
            },
        ) => decl == public,
        (
            Some(owner),
            Item::Declaration {
                kind: DeclarationKind::Class,
                name: decl,
                statements,
                ..
            },
        ) if decl == owner => statements.iter().any(|statement| {
            matches!(statement, Statement::MemberFunction { name: m, .. } if m == public)
        }),
        _ => false,
    }
    })
}

#[cfg(test)]
#[path = "module_binding_resolve_tests.rs"]
mod str_construct_1_tests;
