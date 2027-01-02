// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native symbol naming rules and canonical `bn-interface-2` SHA-256 hashing
//! shared by the frontend, `bn_thunk_build`, `bni` and `bnc`.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

use super::{
    AbiType, BindingTable, HandleBinding, MemberBinding, NativeBinding, Receiver, ResultConvention,
};

/// Prefix line of the canonical interface hash input (`bn-interface-2`). Its
/// number changes with the layout of any record that crosses the boundary, so a
/// library built for another layout is refused when it loads.
pub const INTERFACE_HASH_PREFIX: &str = "bn-interface-2";

/// Converts a Basic Next identifier (`AddInt32`, `ArcHandleBox`, `TOHOUR`) to
/// its deterministic lowercase `snake_case` C symbol component.
#[must_use]
pub fn to_snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            if !out.ends_with('_') {
                out.push('_');
            }
            continue;
        }
        if ch.is_ascii_uppercase() {
            let prev = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(index + 1).copied();
            let boundary = match prev {
                None | Some('_') => false,
                Some(p) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                Some(p) if p.is_ascii_uppercase() => next.is_some_and(|n| n.is_ascii_lowercase()),
                _ => false,
            };
            if boundary && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// The C symbol prefix for an archive (`bn_abi_c` → `bn_abi_c`; `test_lib` → `bn_test_lib`).
#[must_use]
pub fn library_symbol_prefix(archive: &str) -> String {
    if archive.starts_with("bn_") {
        archive.to_owned()
    } else {
        format!("bn_{archive}")
    }
}

/// Default C symbol name for a native member, constructor, or free function.
#[must_use]
pub fn default_member_symbol(archive: &str, class: Option<&str>, member: &str) -> String {
    let prefix = library_symbol_prefix(archive);
    match class {
        Some(class) if member == "CONSTRUCTOR" => {
            format!("{prefix}_{}_new", to_snake_case(class))
        }
        Some(class) => {
            format!(
                "{prefix}_{}_{}",
                to_snake_case(class),
                to_snake_case(member)
            )
        }
        None => format!("{prefix}_{}", to_snake_case(member)),
    }
}

/// The member of a library that submits a task (`Queue.Async`), and the class
/// and operation that wait for its result: `AWAIT` of a `Ticket` calls the
/// default symbol of `Ticket.Await`, which is no member of the module.
pub const TASK_SUBMIT_MEMBER: &str = "Queue.Async";
const TASK_HANDLE_CLASS: &str = "Ticket";
const TASK_AWAIT_OPERATION: &str = "Await";

/// The `uses` name of a library that runs native code the program chooses,
/// which no sandbox confines.
pub const NATIVE_CODE_USE: &str = "NativeCode";

/// The symbols through which a library runs tasks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSymbols<'a> {
    pub submit: &'a str,
    pub wait: String,
}

impl BindingTable {
    /// Whether the library runs native code that the program chooses
    /// ([`NATIVE_CODE_USE`]).
    #[must_use]
    pub fn runs_chosen_native_code(&self) -> bool {
        self.uses.iter().any(|used| used == NATIVE_CODE_USE)
    }

    /// The task symbols of a library that takes a callback in
    /// [`TASK_SUBMIT_MEMBER`]; `None` for a library that runs no task.
    #[must_use]
    pub fn task_symbols(&self) -> Option<TaskSymbols<'_>> {
        let MemberBinding::Native(submit) = self.member(TASK_SUBMIT_MEMBER)? else {
            return None;
        };
        submit
            .parameters
            .contains(&AbiType::Callback)
            .then(|| TaskSymbols {
                submit: &submit.symbol,
                wait: default_member_symbol(
                    &self.archive,
                    Some(TASK_HANDLE_CLASS),
                    TASK_AWAIT_OPERATION,
                ),
            })
    }
}

/// Default C destroy symbol name for a class extending `HOST.NativeHandle`.
#[must_use]
pub fn default_destroy_symbol(archive: &str, class: &str) -> String {
    format!(
        "{}_{}_destroy",
        library_symbol_prefix(archive),
        to_snake_case(class)
    )
}

/// The `bn_<lib>_library_info` symbol name for `archive`.
#[must_use]
pub fn library_info_symbol(archive: &str) -> String {
    format!("{}_library_info", library_symbol_prefix(archive))
}

/// Canonical word for a receiver (`self` or `static`).
#[must_use]
pub const fn receiver_word(receiver: Receiver) -> &'static str {
    match receiver {
        Receiver::Instance => "self",
        Receiver::Static => "static",
    }
}

/// Canonical parameter list (`-` or comma-separated ABI words).
#[must_use]
pub fn params_word(parameters: &[AbiType]) -> String {
    if parameters.is_empty() {
        return "-".to_owned();
    }
    parameters
        .iter()
        .map(|ty| ty.word())
        .collect::<Vec<_>>()
        .join(",")
}

/// Canonical result word (including `|stop:ID+ID`).
#[must_use]
pub fn result_word(convention: ResultConvention, stops: &[bn_diag::DiagId]) -> String {
    match convention {
        ResultConvention::Void => "void".to_owned(),
        ResultConvention::Value(ty) => ty.word().to_owned(),
        ResultConvention::VoidOrError => "void|error".to_owned(),
        ResultConvention::VoidOrStop => format!("void|stop:{}", stop_ids(stops)),
        ResultConvention::ValueOrError(ty) => format!("{}|error", ty.word()),
        ResultConvention::ValueOrNa(ty) => format!("{}|na|stop:{}", ty.word(), stop_ids(stops)),
        ResultConvention::ValueOrNaOrError(ty) => format!("{}|na|error", ty.word()),
        ResultConvention::ErrorOrNa => "error|na".to_owned(),
        ResultConvention::ValueOrStop(ty) => format!("{}|stop:{}", ty.word(), stop_ids(stops)),
    }
}

/// The declared stop ids of a result word, joined by `+`.
fn stop_ids(stops: &[bn_diag::DiagId]) -> String {
    stops
        .iter()
        .map(|id| id.code())
        .collect::<Vec<_>>()
        .join("+")
}

/// Canonical `bn-interface-2` text hashed for `bn_<lib>_library_info`.
///
/// Includes the ABI version, sorted exported constants `(name, type, value)`,
/// sorted native handle destroy symbols, and sorted native member shapes;
/// excludes BN bodies, comments, layout, link requirements, and `HOST`
/// capabilities. [`NATIVE_CODE_USE`] is included: a copy of the descriptor
/// without the record does not match the library.
#[must_use]
pub fn canonical_interface_text(
    table: &BindingTable,
    exported_constants: &[(String, String, String)],
) -> String {
    let mut text = String::new();
    let abi = table.abi.unwrap_or(0);
    let _ = writeln!(text, "{INTERFACE_HASH_PREFIX}");
    let _ = writeln!(text, "abi\t{abi}");

    let mut constants: Vec<&(String, String, String)> = exported_constants.iter().collect();
    constants.sort();
    for (name, ty, value) in constants {
        let _ = writeln!(text, "const\t{name}\t{ty}\t{value}");
    }

    if table.runs_chosen_native_code() {
        let _ = writeln!(text, "uses\t{NATIVE_CODE_USE}");
    }

    for (class, handle) in &table.handles {
        let HandleBinding::Arc { destructor } = handle;
        let _ = writeln!(text, "handle\t{class}\t{destructor}");
    }

    for (member, binding) in &table.members {
        let MemberBinding::Native(NativeBinding {
            symbol,
            parameters,
            result,
            receiver,
            stops,
            ..
        }) = binding
        else {
            continue;
        };
        let _ = writeln!(
            text,
            "native\t{member}\t{symbol}\t{}\t{}\t{}",
            receiver_word(*receiver),
            params_word(parameters),
            result_word(*result, stops),
        );
    }

    text
}

/// SHA-256 digest of [`canonical_interface_text`].
#[must_use]
pub fn compute_interface_hash(
    table: &BindingTable,
    exported_constants: &[(String, String, String)],
) -> [u8; 32] {
    let canonical = canonical_interface_text(table, exported_constants);
    let digest = Sha256::digest(canonical.as_bytes());
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&digest);
    bytes
}

/// Lowercase hexadecimal representation of a 32-byte interface hash.
#[must_use]
pub fn format_interface_hash(hash: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in hash {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Derives the declared numeric return type word for a typed overload member
/// (`ABS_BYTE`, `MIN_INT8_VECTOR`, `Class.Op_FLOAT32`) when it matches the
/// binding's ABI payload type; returns empty otherwise.
#[must_use]
pub fn typed_overload_declared_result(member: &str, result: ResultConvention) -> String {
    let name = member.split_once('.').map_or(member, |(_, m)| m);
    let Some(word) = bn_types::typed_member_type_word(name) else {
        return String::new();
    };
    let matches_abi = matches!(
        (result.payload_type(), bn_types::scalar_test_type(word)),
        (
            Some(AbiType::Int32 | AbiType::Int64),
            Some(bn_types::Type::Integer(_))
        ) | (Some(AbiType::Float64), Some(bn_types::Type::Float(_)))
    );
    if matches_abi {
        word.to_owned()
    } else {
        String::new()
    }
}

/// Derives declared element-type words for vector/region parameters of a typed
/// overload member (`Dot_BYTE`, `MIN_INT32_VECTOR`).
#[must_use]
pub fn typed_overload_declared_parameters(member: &str, parameters: &[AbiType]) -> Vec<String> {
    let name = member.split_once('.').map_or(member, |(_, m)| m);
    let Some(word) = bn_types::typed_member_type_word(name) else {
        return Vec::new();
    };
    parameters
        .iter()
        .map(|abi| match abi {
            AbiType::Vector | AbiType::Region => word.to_owned(),
            _ => String::new(),
        })
        .collect()
}
