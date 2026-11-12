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
/// A counted `FOR` ends instead of overflowing (0.6.md, control flow, C3).
pub const FOR_FITS: &str = "$for_fits";

/// `$stopping()` (`BOOLEAN`): a `STOP` ran in the call just made, so this
/// function releases its locals and stops too (0.6.md, "`STOP`").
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

/// The `BNLog` class whose values are counted handles: a copy retains one,
/// the end of a binding releases one, and the last release destroys it,
/// closing its destination. Lowering and the ownership
/// check apply the same rule; other library types are not counted yet.
pub const BNLOG_COUNTED_CLASS: &str = "Logger";

/// The type name of `HOST.Exec.Result` (catalog `modules`).
#[must_use]
pub fn exec_result() -> &'static str {
    bn_catalog::text("modules", "type.host_exec_result")
}

/// Whether `name` is a HOST value that is a counted handle (`FS.File`, an
/// Exec result, an address list): each binding holds one count in a runtime
/// table, and the end of the last binding closes or frees the value. The
/// lowering, the IR validator and the native backend read this one list.
#[must_use]
pub fn is_counted_host_handle(name: &str) -> bool {
    [
        "type.fs_file",
        "type.host_exec_result",
        "type.host_net_addresses",
    ]
    .iter()
    .any(|key| bn_catalog::text("modules", key) == name)
}

/// A `BNCrypto` handle whose binding holds one count in the runtime table.
/// The last release wipes `Bytes`, `Secret`, `SecretKey` and `PrivateKey`.
#[must_use]
pub fn is_bncrypto_counted_handle(name: &str) -> bool {
    matches!(
        name,
        "Bytes"
            | "Key"
            | "Secret"
            | "SecretKey"
            | "PublicKey"
            | "PrivateKey"
            | "Hasher"
            | "MacStream"
    )
}

/// `BNCrypto.KeyPair`: a record of two counted keys. Releasing the record
/// releases each key's count and frees the record.
#[must_use]
pub fn is_bncrypto_counted_record(name: &str) -> bool {
    name == "KeyPair"
}

/// The `BNJson` class whose binding holds one count in the document table.
pub const BNJSON_COUNTED_CLASS: &str = "Json";

/// The `BNData` class whose binding holds one count in the frame table.
pub const BNDATA_COUNTED_CLASS: &str = "DataFrame";

/// The `BNSqlite` class whose binding holds one count in the connection table.
pub const BNSQLITE_COUNTED_CLASS: &str = "Connection";

/// A `BNCompress` handle whose binding holds one count in the runtime table.
#[must_use]
pub fn is_bncompress_counted_handle(name: &str) -> bool {
    matches!(name, "Bytes" | "ZipArchive")
}

#[cfg(test)]
mod tests {
    use super::{EmittedNameKind, classify, constructor_name};

    #[test]
    fn constructor_name_classifies_as_a_constructor() {
        assert_eq!(constructor_name("Counter"), "Counter.CONSTRUCTOR");
        assert_eq!(
            classify(&constructor_name("Counter")),
            Some(EmittedNameKind::Constructor)
        );
    }

    #[test]
    fn documented_shapes_classify() {
        assert_eq!(classify("Start"), Some(EmittedNameKind::Entry));
        assert_eq!(
            classify("Counter.CONSTRUCTOR"),
            Some(EmittedNameKind::Constructor)
        );
        assert_eq!(
            classify("Counter.DESTRUCTOR"),
            Some(EmittedNameKind::Destructor)
        );
        assert_eq!(
            classify("Counter.$fields"),
            Some(EmittedNameKind::FieldInit)
        );
        assert_eq!(classify("Counter.$init"), Some(EmittedNameKind::Init));
        assert_eq!(classify("Point.$default"), Some(EmittedNameKind::Default));
        assert_eq!(classify("Counter.Inc"), Some(EmittedNameKind::User));
        assert_eq!(classify("Helper"), Some(EmittedNameKind::User));
        assert_eq!(classify("#3.Greeting.Value"), Some(EmittedNameKind::User));
        assert_eq!(classify("#3.Box.$default"), Some(EmittedNameKind::Default));
        assert_eq!(classify("@super:Animal.Speak"), Some(EmittedNameKind::User));
        assert_eq!(
            classify("@super:Animal.DESTRUCTOR"),
            Some(EmittedNameKind::Destructor)
        );
    }

    #[test]
    fn intrinsics_are_callees_not_functions() {
        assert!(super::is_intrinsic("$for_condition"));
        assert!(!super::is_intrinsic("$for_step"));
        assert_eq!(
            classify("$for_condition"),
            None,
            "intrinsics never appear as functions"
        );
    }

    #[test]
    fn undocumented_shapes_are_rejected() {
        for bogus in [
            "",
            ".",
            "Counter.",
            ".Inc",
            "Counter.$bogus",
            "Counter.$fields.extra",
            "#x.Name",
            "#.Name",
            "3Name",
            "Counter.Inc.Twice",
            "$bogus_intrinsic",
        ] {
            assert_eq!(classify(bogus), None, "{bogus:?} must not classify");
        }
    }
}
