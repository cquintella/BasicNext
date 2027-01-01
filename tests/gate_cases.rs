//! Every case of the gate inventory is bound to an executable test.
//!
//! A row's evidence names one test per case C1–C6. Validation fails, with
//! the rule ID and case, for a missing case, a case mapped twice, a binding
//! that matches zero `#[test]` functions, and a rule-test binding on a row
//! that has no rule test. Until the full matrix is enforced, the
//! real inventory is checked for well-formed bindings and its missing cases
//! are reported, not blocking.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[allow(dead_code, reason = "only test_functions is used here")]
#[path = "support/gate_discovery.rs"]
mod gate_discovery;
#[path = "support/gate_evidence.rs"]
mod gate_evidence;
#[allow(
    dead_code,
    reason = "the inventory cells are read by tests/gate_index.rs"
)]
#[path = "support/gate_inventory.rs"]
mod gate_inventory;

use gate_evidence::{Completeness, EvidenceCheck};
use gate_inventory::{Binding, CASE_IDS, CaseId, GATE_INVENTORY, GateRow};
use support::workspace_root;

const NO_PYTHON: &str = "tests/gates/no_python.rs";
const NO_PYTHON_RULE: &str = "the_tree_has_no_python";
const PLANTED_FILE: &str = "the_no_python_gate_finds_a_python_file_and_a_python_call";
const AUDITED: &str = "the_no_python_gate_finds_the_audited_spellings";

/// A row whose six cases all name real tests (test data over real files).
const COMPLETE: &[(CaseId, Binding)] = &[
    (CaseId::C1, Binding::RuleTest),
    (
        CaseId::C2,
        Binding::Test {
            file: NO_PYTHON,
            test: PLANTED_FILE,
        },
    ),
    (
        CaseId::C3,
        Binding::Test {
            file: NO_PYTHON,
            test: AUDITED,
        },
    ),
    (
        CaseId::C4,
        Binding::Test {
            file: NO_PYTHON,
            test: NO_PYTHON_RULE,
        },
    ),
    (
        CaseId::C5,
        Binding::Test {
            file: NO_PYTHON,
            test: PLANTED_FILE,
        },
    ),
    (
        CaseId::C6,
        Binding::Test {
            file: NO_PYTHON,
            test: AUDITED,
        },
    ),
];

fn row(evidence: &'static [(CaseId, Binding)]) -> GateRow {
    let base = GATE_INVENTORY
        .iter()
        .find(|row| row.id == "NO-PYTHON")
        .copied()
        .expect("the NO-PYTHON row");
    GateRow { evidence, ..base }
}

fn strict_findings(evidence: Vec<(CaseId, Binding)>) -> Vec<String> {
    let evidence: &'static [(CaseId, Binding)] = Vec::leak(evidence);
    EvidenceCheck::new(&workspace_root(), Completeness::Required)
        .findings(&[row(evidence)])
        .expect("read the evidence files")
}

fn assert_only(findings: &[String], expected: &str) {
    assert!(
        findings.len() == 1 && findings[0].starts_with(expected),
        "expected one finding starting {expected:?}, got {findings:#?}"
    );
}

#[test]
fn a_complete_row_passes_strict_validation() {
    assert_eq!(strict_findings(COMPLETE.to_vec()), Vec::<String>::new());
}

#[test]
fn each_missing_case_fails_with_its_rule_and_case() {
    for missing in CASE_IDS {
        let evidence = COMPLETE
            .iter()
            .copied()
            .filter(|(case, _)| *case != missing)
            .collect();
        assert_only(
            &strict_findings(evidence),
            &format!("NO-PYTHON {missing:?}: missing"),
        );
    }
}

#[test]
fn a_duplicate_mapping_fails() {
    let mut evidence = COMPLETE.to_vec();
    evidence.push((
        CaseId::C3,
        Binding::Test {
            file: NO_PYTHON,
            test: NO_PYTHON_RULE,
        },
    ));
    assert_only(
        &strict_findings(evidence),
        "NO-PYTHON C3: mapped more than once",
    );
}

#[test]
fn a_binding_matching_zero_tests_fails() {
    let mut evidence = COMPLETE.to_vec();
    evidence[4] = (
        CaseId::C5,
        Binding::Test {
            file: NO_PYTHON,
            test: "the_tree_has_no_python_at_all",
        },
    );
    assert_only(
        &strict_findings(evidence),
        "NO-PYTHON C5: matches zero tests",
    );
    let mut evidence = COMPLETE.to_vec();
    evidence[5] = (
        CaseId::C6,
        Binding::Test {
            file: "tests/gates/absent.rs",
            test: NO_PYTHON_RULE,
        },
    );
    assert_only(
        &strict_findings(evidence),
        "NO-PYTHON C6: matches zero tests",
    );
}

#[test]
fn a_rule_test_binding_needs_a_rule_test() {
    let shell = GATE_INVENTORY
        .iter()
        .find(|row| row.id == "SHARED-CORES-DISPATCH")
        .copied()
        .expect("the SHARED-CORES-DISPATCH row");
    let findings = EvidenceCheck::new(&workspace_root(), Completeness::Reported)
        .findings(&[GateRow {
            evidence: &[(CaseId::C1, Binding::RuleTest)],
            ..shell
        }])
        .expect("read the evidence files");
    assert_only(&findings, "SHARED-CORES-DISPATCH C1: no rule test");
}

#[test]
fn the_inventory_bindings_resolve() {
    let findings = EvidenceCheck::new(&workspace_root(), Completeness::Reported)
        .findings(GATE_INVENTORY)
        .expect("read the evidence files");
    assert!(
        findings.is_empty(),
        "malformed evidence:\n{}",
        findings.join("\n")
    );
}

#[test]
#[ignore = "report: prints the missing cases of the real inventory"]
fn report_missing_cases() {
    let findings = EvidenceCheck::new(&workspace_root(), Completeness::Required)
        .findings(GATE_INVENTORY)
        .expect("read the evidence files");
    println!("{} missing or malformed cases", findings.len());
    for finding in findings {
        println!("{finding}");
    }
}
