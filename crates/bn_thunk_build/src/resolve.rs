// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Resolves a `binding 2` descriptor against a [`ModuleSource`] using the same
//! naming rules, shape derivation, and `bn-interface-1` hash as the frontend.

use std::collections::BTreeMap;

use bn_ir::binding::{
    AbiType, BindingTable, HandleBinding, MemberBinding, NativeBinding, Receiver, ResultConvention,
    ResultFlags, compute_interface_hash, default_destroy_symbol, default_member_symbol,
    typed_overload_declared_parameters, typed_overload_declared_result,
};

use crate::module::{ModuleSource, Signature};

/// Resolves `raw` against `module`, deriving handle destroy symbols, member
/// bindings, and the `bn-interface-1` hash.
///
/// # Errors
///
/// Returns a message when a descriptor override does not match `module` or a
/// signature uses an unsupported ABI type.
pub fn resolve_table(module: &ModuleSource, mut raw: BindingTable) -> Result<BindingTable, String> {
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

    for class in module.native_handle_classes() {
        let destructor = raw
            .destroy_overrides
            .remove(class)
            .unwrap_or_else(|| default_destroy_symbol(&raw.archive, class));
        resolved
            .handles
            .insert(class.clone(), HandleBinding::Arc { destructor });
    }
    if let Some((extra, _)) = raw.destroy_overrides.iter().next() {
        return Err(format!(
            "destroy override for `{extra}`, which does not extend HOST.NativeHandle"
        ));
    }

    for (member_key, sig) in module.signatures() {
        if !sig.bodyless {
            if raw.symbol_overrides.contains_key(member_key)
                || raw.stop_overrides.contains_key(member_key)
                || raw.members.contains_key(member_key)
            {
                return Err(format!(
                    "descriptor overrides BN-bodied member `{member_key}`"
                ));
            }
            resolved
                .members
                .insert(member_key.to_owned(), MemberBinding::Body);
            continue;
        }
        let (class, name) = member_key
            .split_once('.')
            .map_or((None, member_key), |(c, m)| (Some(c), m));
        let receiver = if sig.is_static || name == "CONSTRUCTOR" {
            Receiver::Static
        } else {
            Receiver::Instance
        };
        let symbol = raw
            .symbol_overrides
            .remove(member_key)
            .unwrap_or_else(|| default_member_symbol(&raw.archive, class, name));
        let stops = raw.stop_overrides.remove(member_key).unwrap_or_default();
        let parameters = sig
            .parameters
            .iter()
            .map(|ty| derive_param_type(module, ty))
            .collect::<Vec<_>>();
        let (result, declared_result) = derive_result(module, sig, !stops.is_empty())
            .map_err(|e| format!("{member_key}: {e}"))?;
        let declared_parameters = sig
            .parameters
            .iter()
            .zip(&parameters)
            .map(|(ty, abi)| derive_declared_param_text(ty, *abi))
            .collect();
        let derived = NativeBinding {
            symbol,
            parameters,
            result,
            receiver,
            stops,
            declared_parameters,
            declared_result,
        };
        let binding =
            if let Some(MemberBinding::Native(mut explicit)) = raw.members.remove(member_key) {
                if explicit.declared_parameters.is_empty() {
                    explicit.declared_parameters = derived.declared_parameters;
                }
                if explicit.declared_result.is_empty() {
                    explicit.declared_result = derived.declared_result;
                }
                explicit
            } else {
                derived
            };
        resolved
            .members
            .insert(member_key.to_owned(), MemberBinding::Native(binding));
    }

    if let Some((extra, _)) = raw.symbol_overrides.iter().next() {
        return Err(format!("symbol override for unknown member `{extra}`"));
    }
    if let Some((extra, _)) = raw.stop_overrides.iter().next() {
        return Err(format!("stop override for unknown member `{extra}`"));
    }
    for (member, binding) in raw.members {
        resolved.members.insert(
            member.clone(),
            attach_typed_overload_declared(&member, binding),
        );
    }

    resolved.interface_hash = Some(compute_interface_hash(
        &resolved,
        module.exported_constants(),
    ));
    Ok(resolved)
}

fn attach_typed_overload_declared(member: &str, binding: MemberBinding) -> MemberBinding {
    match binding {
        MemberBinding::Native(mut native) => {
            if native.declared_parameters.is_empty() {
                native.declared_parameters =
                    typed_overload_declared_parameters(member, &native.parameters);
            }
            if native.declared_result.is_empty() {
                native.declared_result = typed_overload_declared_result(member, native.result);
            }
            MemberBinding::Native(native)
        }
        MemberBinding::Body => MemberBinding::Body,
    }
}

fn derive_param_type(module: &ModuleSource, ty: &str) -> AbiType {
    let ty = ty.trim();
    if ty == "STRING OR NULL" || ty == "NULL OR STRING" {
        return AbiType::String;
    }
    derive_single_type(module, ty, false)
}

fn derive_result(
    module: &ModuleSource,
    sig: &Signature,
    has_stops: bool,
) -> Result<(ResultConvention, String), String> {
    if sig.full_result.is_empty() {
        let result = if has_stops {
            ResultConvention::ValueOrStop(AbiType::Handle)
        } else {
            ResultConvention::Value(AbiType::Handle)
        };
        return Ok((result, String::new()));
    }
    let parts: Vec<&str> = sig.full_result.split(" OR ").map(str::trim).collect();
    let has_error = parts.contains(&"Error");
    let has_na = parts.contains(&"NA");
    let has_void = parts.contains(&"VOID");
    let payload: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|p| !matches!(*p, "Error" | "NA" | "VOID"))
        .collect();
    if has_void {
        return match (has_error, has_na, has_stops) {
            (false, false, false) => Ok((ResultConvention::Void, String::new())),
            (true, false, false) => Ok((ResultConvention::VoidOrError, String::new())),
            _ => Err(format!("unsupported VOID result `{}`", sig.full_result)),
        };
    }
    if payload.is_empty() {
        if has_error && has_na && !has_stops {
            return Ok((ResultConvention::ErrorOrNa, String::new()));
        }
        return Err(format!("unsupported result `{}`", sig.full_result));
    }
    if payload.len() != 1 {
        return Err(format!("multiple payload types `{}`", sig.full_result));
    }
    let widen = has_error || has_na || has_stops;
    let abi = derive_single_type(module, payload[0], widen);
    let declared = match abi {
        AbiType::Int32 | AbiType::Int64 | AbiType::Float64 => payload[0].to_owned(),
        AbiType::Handle => module.qualified(payload[0]),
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
    .ok_or_else(|| {
        format!(
            "stop convention cannot combine with Error or NA `{}`",
            sig.full_result
        )
    })?;
    Ok((convention, declared))
}

fn derive_declared_param_text(ty: &str, abi: AbiType) -> String {
    let ty = ty.trim();
    match abi {
        AbiType::Vector => ty
            .split('[')
            .next()
            .map(str::trim)
            .unwrap_or_default()
            .to_owned(),
        AbiType::Region => ty
            .strip_prefix("POINTER TO ")
            .and_then(|rest| rest.strip_suffix("[]"))
            .map(str::trim)
            .unwrap_or_default()
            .to_owned(),
        _ => String::new(),
    }
}

fn derive_single_type(module: &ModuleSource, ty: &str, widen_int: bool) -> AbiType {
    if ty.starts_with("POINTER TO ") {
        return AbiType::Region;
    }
    if ty.contains('[') {
        return AbiType::Vector;
    }
    if ty.starts_with("FUNCTION(") {
        return AbiType::Callback;
    }
    match ty {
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
            let qualified = module.qualified(ty);
            if matches!(qualified.as_str(), "ENDPOINT" | "HOST.Net.Endpoint") {
                return AbiType::Endpoint;
            }
            if matches!(qualified.as_str(), "CIDR" | "HOST.Net.CIDR") {
                return AbiType::Cidr;
            }
            if matches!(qualified.as_str(), "ADDRESS" | "HOST.Net.Address") {
                return AbiType::Address;
            }
            if module.struct_def(ty).is_some() {
                return AbiType::Struct;
            }
            AbiType::Handle
        }
    }
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod str_construct_1_tests;
