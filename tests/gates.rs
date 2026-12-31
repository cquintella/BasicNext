//! Repository gates and their in-process regression checks.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/dependency_rules.rs"]
mod dependency_rules;
#[allow(
    dead_code,
    reason = "shared grammar checker; LR analysis used by tests/gate_grammar.rs"
)]
#[path = "support/grammar_checker/mod.rs"]
mod grammar_checker;
#[path = "support/migration_target.rs"]
mod migration_target;
mod support;

#[path = "gates/binding_table.rs"]
mod binding_table;
#[path = "gates/bni_performance.rs"]
mod bni_performance;
#[path = "gates/callee_names.rs"]
mod callee_names;
#[path = "gates/catalog_keys.rs"]
mod catalog_keys;
#[path = "gates/core_library_names.rs"]
mod core_library_names;
#[path = "gates/dependency_gate.rs"]
mod dependency_gate;
#[path = "gates/grammar_unambiguous.rs"]
mod grammar_unambiguous;
#[path = "gates/language_autonomy.rs"]
mod language_autonomy;
#[path = "gates/migration_ledger.rs"]
mod migration_ledger;
#[path = "gates/no_python.rs"]
mod no_python;
#[path = "gates/panic_boundary.rs"]
mod panic_boundary;
#[path = "gates/pre_commit.rs"]
mod pre_commit;
#[path = "gates/public_references.rs"]
mod public_references;
#[path = "gates/shared_cores.rs"]
mod shared_cores;
#[path = "gates/shared_logic.rs"]
mod shared_logic;
#[path = "gates/source_size.rs"]
mod source_size;
#[path = "gates/spec_decisions.rs"]
mod spec_decisions;
#[path = "gates/suppressions.rs"]
mod suppressions;
#[path = "gates/test_prereqs.rs"]
mod test_prereqs;
#[path = "gates/test_support.rs"]
mod test_support;
#[path = "gates/text_literals.rs"]
mod text_literals;
#[path = "gates/unsafe_locations.rs"]
mod unsafe_locations;

#[path = "gates/abi_exports.rs"]
mod abi_exports;
#[path = "gates/abi_sdk.rs"]
mod abi_sdk;
#[path = "gates/distribution.rs"]
mod distribution;
#[path = "gates/test_layout.rs"]
mod test_layout;
