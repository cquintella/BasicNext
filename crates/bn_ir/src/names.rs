// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If applicable, see the MPL-2.0 license.

//! The function-name protocol of the IR.
//!
//! Lowering spells synthesised functions by convention;
//! what a function *is* lives in `Function::kind` / `owner`, and this
//! table is informative for lowered functions. It stays load-bearing for
//! callees that have no body in the module — intrinsics and provider-backed
//! stubs (standard modules are not lowered) — which backends classify through
//! [`classify`].

/// Core guard for the live state of a source-managed value.
pub const REQUIRE_LIVE: &str = "RequireLive";

/// The types that the language itself declares by name. They are visible in
/// every module, so a program cannot declare a type with one of these names.
pub const CORE_TYPES: &[&str] = &["Error", "Task"];

/// Whether `name` is one of [`CORE_TYPES`].
#[must_use]
pub fn is_core_type(name: &str) -> bool {
    CORE_TYPES.contains(&name)
}

/// Type of the direct lifetime guard.
#[must_use]
pub fn require_live_signature() -> bn_types::Type {
    use bn_types::Type;
    Type::Function {
        parameters: vec![Type::Boolean],
        return_type: Box::new(Type::Named("VOID".into())),
    }
}

/// What a function name says about the function.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmittedNameKind {
    /// The program entry point.
    Entry,
    /// `<Class>.CONSTRUCTOR` — the class constructor body.
    Constructor,
    /// `<Class>.DESTRUCTOR` — the class destructor body.
    Destructor,
    /// `<Class>.$fields` — field-initialiser prologue run by `NEW`.
    FieldInit,
    /// `<Class>.$init` — construction helper (allocate + fields + constructor).
    Init,
    /// `<Struct>.$default` — value-type default constructor.
    Default,
    /// `<Class>.$release` — field release run by ARC after the destructor.
    ReleaseFields,
    /// `<Class>.<Method>` or `<Module>.<Function>` — a user function or method.
    User,
}

/// Suffixes (after the last `.`) that name a synthesised function. Backends
/// may match these and nothing else.
pub(crate) const SYNTHESISED_SUFFIXES: &[(&str, EmittedNameKind)] = &[
    (CONSTRUCTOR_SUFFIX, EmittedNameKind::Constructor),
    ("DESTRUCTOR", EmittedNameKind::Destructor),
    ("$fields", EmittedNameKind::FieldInit),
    ("$init", EmittedNameKind::Init),
    ("$default", EmittedNameKind::Default),
    ("$release", EmittedNameKind::ReleaseFields),
];

/// The hidden field that says every field `class` declares has its value, so its
/// `DESTRUCTOR` may run (0.7.md, "First value in the constructor").
#[must_use]
pub fn built_field(class: &str) -> String {
    format!("$built {class}")
}

/// Whether the lowering made the field `name`: no program can name it.
#[must_use]
pub fn is_hidden_field(name: &str) -> bool {
    name.starts_with('$')
}

/// Suffix of a class constructor (`<Class>.CONSTRUCTOR`).
pub const CONSTRUCTOR_SUFFIX: &str = "CONSTRUCTOR";

/// The emitted name of `class`'s constructor (`<Class>.CONSTRUCTOR`).
#[must_use]
pub fn constructor_name(class: &str) -> String {
    format!("{class}.{CONSTRUCTOR_SUFFIX}")
}

/// Name of the entry function.
pub const ENTRY: &str = "Start";

/// Name of the synthetic interactive session entry function.
pub const SESSION_ENTRY: &str = "__session_entry";

/// Prefix of a super-call target (`@super:<Class>.<Method>`), resolved by the
/// backends to the base implementation, never dispatched dynamically.
pub const SUPER_PREFIX: &str = "@super:";

/// Prefix of an imported module namespace (`#<ModuleId>.<Name>`).
pub const MODULE_PREFIX: char = '#';

/// Intrinsic callees: names a `Call` may target that have **no** `Function`
/// body in the module. Every backend must implement each one natively; the
/// frontend must not emit a callee starting with `$` outside this list.
pub const INTRINSICS: &[&str] = &[FOR_CONDITION, FOR_FITS, STOPPING, STOP_CODE];

/// `FOR` loop test: `$for_condition(current, end, step)`.
pub const FOR_CONDITION: &str = "$for_condition";

/// `$for_fits(current, step)`: `current + step` stays inside `current`'s type.
/// A counted `FOR` ends instead of overflowing (0.7.md, control flow, C3).
pub const FOR_FITS: &str = "$for_fits";

/// `$stopping()` (`BOOLEAN`): a `STOP` ran in the call just made, so this
/// function releases its locals and stops too (0.7.md, "`STOP`").
pub const STOPPING: &str = "$stopping";

/// `$stop_code()` (`INTEGER`): the code of that `STOP`.
pub const STOP_CODE: &str = "$stop_code";

/// Marker shared by synthesised suffixes and intrinsics.
pub const SYNTHESISED_MARKER: char = '$';

/// Whether a callee name is a documented intrinsic.
#[must_use]
pub fn is_intrinsic(name: &str) -> bool {
    INTRINSICS.contains(&name)
}

/// Classifies an emitted function name, or `None` when the name follows no
/// documented pattern (a lowering bug or an undocumented extension).
#[must_use]
pub fn classify(name: &str) -> Option<EmittedNameKind> {
    let name = name.strip_prefix(SUPER_PREFIX).unwrap_or(name);
    if name == ENTRY || name == SESSION_ENTRY {
        return Some(EmittedNameKind::Entry);
    }
    let body = match name.strip_prefix(MODULE_PREFIX) {
        Some(rest) => {
            let (id, rest) = rest.split_once('.')?;
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest
        }
        None => name,
    };
    if body.is_empty() || body.starts_with('.') || body.ends_with('.') {
        return None;
    }
    let mut parts = body.split('.');
    let head = parts.next()?;
    let tail: Vec<&str> = parts.collect();
    if !is_identifier(head) {
        return None;
    }
    match tail.as_slice() {
        [] => Some(EmittedNameKind::User),
        [member] => {
            if let Some((_, kind)) = SYNTHESISED_SUFFIXES
                .iter()
                .find(|(suffix, _)| suffix == member)
            {
                return Some(*kind);
            }
            is_identifier(member).then_some(EmittedNameKind::User)
        }
        _ => None,
    }
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The type name of `HOST.Exec.Result` (catalog `modules`).
#[must_use]
pub fn exec_result() -> &'static str {
    bn_catalog::text("modules", "type.host_exec_result")
}

/// Whether `name` is a HOST value the runtime counts (`FS.File`, an Exec
/// result, and the `HOST.Net` values: address, address list, prefix, endpoint,
/// datagram and echo reply): each binding holds one count, and the end of the
/// last binding closes or frees the value. A socket is not one: `Close` ends it. The
/// lowering, the IR validator and the native backend read this one list.
#[must_use]
pub fn is_counted_host_handle(name: &str) -> bool {
    [
        "type.fs_file",
        "type.host_exec_result",
        "type.host_net_address",
        "type.host_net_addresses",
        "type.host_net_endpoint",
        "type.host_net_ping_reply",
        "type.host_net_udp_packet",
    ]
    .iter()
    .any(|key| bn_catalog::text("modules", key) == name)
        || bn_catalog::text("net", "type.cidr") == name
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
