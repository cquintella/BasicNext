//! C1–C6 for the dependency and placement rules.
//!
//! Every architecture row of the gate inventory has a specification below.
//! Each case runs the production checker on an isolated copy of the tracked
//! sources with one reversible change and asserts its verdict:
//! C1 the tracked tree is clean; C2 a seeded violation is rejected by that
//! rule alone; C3 every rejection names the seeded component; C4 a new
//! workspace member is scanned (or the rule's fixed scope ignores it); C5 a
//! stale exception, configuration or registration is detected; C6 an
//! unavailable input is a checker failure, never a pass or a rule verdict.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/dependency_rules.rs"]
mod dependency_rules;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_bench.rs"]
mod gate_bench;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_discovery.rs"]
mod gate_discovery;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_inventory.rs"]
mod gate_inventory;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_runner.rs"]
mod gate_runner;

#[path = "support/gate_arch_specs.rs"]
mod gate_arch_specs;

use gate_arch_specs::ARCH;
use gate_inventory::GATE_INVENTORY;

#[test]
fn every_architecture_row_has_a_specification() {
    let specified: Vec<&str> = ARCH.iter().map(|spec| spec.id).collect();
    for row in GATE_INVENTORY
        .iter()
        .filter(|row| row.id.starts_with("DEPS-") || row.id.starts_with("SHARED-CORES-"))
    {
        if matches!(row.id, "DEPS-ADVISORIES" | "DEPS-LICENSES") {
            continue;
        }
        assert!(
            specified.contains(&row.id),
            "{} has no architecture specification",
            row.id
        );
    }
    for spec in ARCH {
        assert!(
            GATE_INVENTORY.iter().any(|row| row.id == spec.id),
            "{} is not an inventory row",
            spec.id
        );
    }
}

#[test]
fn arch_c1_the_tracked_tree_is_clean() {
    gate_bench::c1_the_tracked_tree_is_clean(ARCH);
}

#[test]
fn arch_c2_a_seeded_violation_is_rejected_by_its_rule_alone() {
    gate_bench::c2_a_seeded_violation_is_rejected_by_its_rule_alone(ARCH);
}

#[test]
fn arch_c3_every_rejection_names_the_seeded_component() {
    gate_bench::c3_every_rejection_names_the_seeded_component(ARCH);
}

#[test]
fn arch_c4_a_new_member_is_scanned_or_explicitly_out_of_scope() {
    gate_bench::c4_a_new_member_is_scanned_or_explicitly_out_of_scope(ARCH);
}

#[test]
fn arch_c5_a_stale_exception_configuration_or_registration_is_detected() {
    gate_bench::c5_a_stale_exception_configuration_or_registration_is_detected(ARCH);
}

#[test]
fn arch_c6_an_unavailable_input_is_a_checker_failure() {
    gate_bench::c6_an_unavailable_input_is_a_checker_failure(ARCH);
}
