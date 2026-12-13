//! Mutation tests of the gate checkers.
//!
//! A gate case proves something only if it fails when the checker is wrong.
//! Each mutant below changes one production checker in an isolated copy of
//! the tracked tree, in one of four required ways: it inverts a condition,
//! omits a rejection, skips a scanned directory, or always passes. The copy's
//! checker is the one the bench runs. For every mutant, the intended case of
//! the named rule first passes on the unchanged copy (the control); the mutant
//! then still parses (`bash -n`, a shell checker's build) and the same case
//! fails with the outcome the mutation predicts.
//!
//! An equivalent mutant changes the text but no verdict the cases can see; it
//! is listed apart, with the reason, and checked to stay green, because it is
//! no evidence of a case's sensitivity.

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
#[path = "support/gate_arch_specs.rs"]
mod gate_arch_specs;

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

use std::process::Command;

use gate_arch_specs::ARCH;
use gate_bench::{GateSpec, Workbench};
use gate_inventory::CaseId;

const FORBIDDEN_DEPS: &str = "scripts/check-forbidden-deps.sh";
const SHARED_CORES: &str = "tests/check-shared-cores.sh";
/// The checkers mutated here: each must carry every required kind.
const MUTATED_CHECKERS: &[&str] = &[FORBIDDEN_DEPS, SHARED_CORES];

/// The four required kinds of mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Invert,
    Omit,
    SkipDirectory,
    AlwaysPass,
}

const REQUIRED_KINDS: &[Kind] = &[
    Kind::Invert,
    Kind::Omit,
    Kind::SkipDirectory,
    Kind::AlwaysPass,
];

/// One non-equivalent mutant: `from` occurs once in `file` and becomes `to`;
/// case `case` of rule `rule` must then fail, its report holding `outcome`.
struct Mutant {
    name: &'static str,
    kind: Kind,
    file: &'static str,
    from: &'static str,
    to: &'static str,
    rule: &'static str,
    case: CaseId,
    outcome: &'static str,
}

const MUTANTS: &[Mutant] = &[
    Mutant {
        name: "an allowlisted record is the one rejected",
        kind: Kind::Invert,
        file: FORBIDDEN_DEPS,
        from: "    if ! grep -Fqx -- \"$record\" \"$allowlist\"; then\n      gate_reject DEPS-BACKEND-FRONTEND",
        to: "    if grep -Fqx -- \"$record\" \"$allowlist\"; then\n      gate_reject DEPS-BACKEND-FRONTEND",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C2,
        outcome: "Clean",
    },
    Mutant {
        name: "a missing allowlist passes",
        kind: Kind::Invert,
        file: FORBIDDEN_DEPS,
        from: "missing allowlist: $allowlist\" >&2; exit 2; }",
        to: "missing allowlist: $allowlist\" >&2; exit 0; }",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C6,
        outcome: "Clean",
    },
    Mutant {
        // Not equivalent: under `set -e` a `while` loop whose input
        // redirection fails does not stop the script, so it passes.
        name: "the allowlist existence check is removed",
        kind: Kind::Omit,
        file: FORBIDDEN_DEPS,
        from: "[[ -f \"$allowlist\" ]] || { echo \"missing allowlist: $allowlist\" >&2; exit 2; }\n",
        to: "",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C6,
        outcome: "Clean",
    },
    Mutant {
        name: "the backend-to-frontend rejection is dropped",
        kind: Kind::Omit,
        file: FORBIDDEN_DEPS,
        from: "gate_reject DEPS-BACKEND-FRONTEND \"forbidden dependency (backend→frontend): $record\"",
        to: ": \"forbidden dependency (backend→frontend): $record\"",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C2,
        outcome: "Clean",
    },
    Mutant {
        name: "a moved allowlist line is not reported stale",
        kind: Kind::Omit,
        file: FORBIDDEN_DEPS,
        from: "gate_reject DEPS-ALLOWLIST-STALE \"stale allowlist record (line changed): $record\"",
        to: ": \"stale allowlist record (line changed): $record\"",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C5,
        outcome: "moved violation",
    },
    Mutant {
        name: "a workspace member outside the scope lists is not scanned",
        kind: Kind::SkipDirectory,
        file: FORBIDDEN_DEPS,
        from: "    listed \"$member\" && continue\n",
        to: "    continue\n",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C4,
        outcome: "expected rejection: true: Clean",
    },
    Mutant {
        name: "the check stops before it scans",
        kind: Kind::AlwaysPass,
        file: FORBIDDEN_DEPS,
        from: "cd \"$repo_root\"\n",
        to: "exit 0\n",
        rule: "DEPS-BACKEND-FRONTEND",
        case: CaseId::C2,
        outcome: "Clean",
    },
    Mutant {
        name: "only the allowed spawners are rejected",
        kind: Kind::Invert,
        file: SHARED_CORES,
        from: "[[ $file =~ $allowed_spawn ]] || gate_reject",
        to: "! [[ $file =~ $allowed_spawn ]] || gate_reject",
        rule: "SHARED-CORES-SPAWN",
        case: CaseId::C3,
        outcome: "expected rejections naming crates/bn_value/src/gate_probe.rs",
    },
    Mutant {
        name: "a missing required input passes",
        kind: Kind::Invert,
        file: SHARED_CORES,
        from: "required input is missing: $required\" >&2\n    exit 2",
        to: "required input is missing: $required\" >&2\n    exit 0",
        rule: "SHARED-CORES-SPAWN",
        case: CaseId::C6,
        outcome: "Clean",
    },
    Mutant {
        name: "the duplicated Net core rejection is dropped",
        kind: Kind::Omit,
        file: SHARED_CORES,
        from: "gate_reject SHARED-CORES-NET",
        to: ": SHARED-CORES-NET",
        rule: "SHARED-CORES-NET",
        case: CaseId::C2,
        outcome: "Clean",
    },
    Mutant {
        name: "the crates directory is not scanned",
        kind: Kind::SkipDirectory,
        file: SHARED_CORES,
        from: "scan_dirs=(src crates)",
        to: "scan_dirs=(src)",
        rule: "SHARED-CORES-SPAWN",
        case: CaseId::C2,
        outcome: "Clean",
    },
    Mutant {
        name: "rejections exit with success",
        kind: Kind::AlwaysPass,
        file: SHARED_CORES,
        from: "exit \"$GATE_STATUS\"",
        to: "exit 0",
        rule: "SHARED-CORES-SPAWN",
        case: CaseId::C2,
        outcome: "CheckerFailure",
    },
];

/// A mutant no case can tell from the checker, and why: it is no evidence.
struct Equivalent {
    name: &'static str,
    file: &'static str,
    from: &'static str,
    to: &'static str,
    rule: &'static str,
    case: CaseId,
    reason: &'static str,
}

const EQUIVALENTS: &[Equivalent] = &[Equivalent {
    name: "the scan files are not removed on exit",
    file: SHARED_CORES,
    from: "trap 'rm -f \"$scan\" \"$spawners\"' EXIT\n",
    to: "",
    rule: "SHARED-CORES-SPAWN",
    case: CaseId::C2,
    reason: "the trap only removes temporary files: every verdict is the same",
}];

fn spec(rule: &str) -> &'static GateSpec {
    ARCH.iter()
        .find(|spec| spec.id == rule)
        .unwrap_or_else(|| panic!("{rule} has no architecture specification"))
}

/// `bash -n` on the copy's checker: the mutant still parses.
fn parses(bench: &Workbench, file: &str) -> Result<(), String> {
    let output = Command::new("bash")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg("-n")
        .arg(bench.root().join(file))
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// Runs the control, applies the mutation, and returns the mutant's case
/// result; the copy is restored before returning.
fn run_mutant(
    bench: &mut Workbench,
    file: &str,
    from: &str,
    to: &str,
    rule: &str,
    case: CaseId,
) -> Result<Result<(), String>, String> {
    let spec = spec(rule);
    gate_bench::case(spec, case, bench).map_err(|problem| format!("control failed: {problem}"))?;
    let change = bench
        .mutate(file, from, to)
        .map_err(|error| format!("cannot mutate: {error}"))?;
    let built = parses(bench, file);
    let result = gate_bench::case(spec, case, bench);
    change.restore().map_err(|error| error.to_string())?;
    built.map_err(|error| format!("the mutant does not parse: {error}"))?;
    Ok(result)
}

#[test]
fn every_mutated_checker_carries_every_required_kind() {
    for checker in MUTATED_CHECKERS {
        for kind in REQUIRED_KINDS {
            assert!(
                MUTANTS
                    .iter()
                    .any(|mutant| mutant.file == *checker && mutant.kind == *kind),
                "{checker} has no {kind:?} mutant"
            );
        }
    }
}

#[test]
fn each_mutant_parses_and_fails_its_case_after_a_green_control() {
    let mut bench = Workbench::with_tree_checkers();
    let failures: Vec<String> = MUTANTS
        .iter()
        .filter_map(|mutant| {
            let problem = match run_mutant(
                &mut bench,
                mutant.file,
                mutant.from,
                mutant.to,
                mutant.rule,
                mutant.case,
            ) {
                Err(problem) => problem,
                Ok(Ok(())) => "survived: the case still passes".to_owned(),
                Ok(Err(report)) if report.contains(mutant.outcome) => return None,
                Ok(Err(report)) => format!("failed without {:?}: {report}", mutant.outcome),
            };
            Some(format!(
                "{} {:?} ({:?} of {}): {problem}",
                mutant.name, mutant.kind, mutant.case, mutant.rule
            ))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn each_equivalent_mutant_leaves_its_case_green() {
    let mut bench = Workbench::with_tree_checkers();
    let failures: Vec<String> = EQUIVALENTS
        .iter()
        .filter_map(|mutant| {
            match run_mutant(
                &mut bench,
                mutant.file,
                mutant.from,
                mutant.to,
                mutant.rule,
                mutant.case,
            ) {
                Ok(Ok(())) => None,
                Ok(Err(report)) => Some(format!(
                    "{} is not equivalent ({}): {report}",
                    mutant.name, mutant.reason
                )),
                Err(problem) => Some(format!("{}: {problem}", mutant.name)),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
