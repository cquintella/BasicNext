//! Integrity of the gate exception lists.
//!
//! Every exception list of the tracked tree is read by one row below (or
//! named, with its reason, as no gate's list). For each row, on an isolated
//! copy of the tree: the seeded violation with its exact entry passes (the
//! control); the same entry listed twice, an entry for nothing (stale), a
//! wider entry than the violation needs, and an entry without its reason
//! are each rejected by the list's rules; and with the accepted violation in
//! place, a new violation beside it is still rejected, named.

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

use gate_bench::{Owner, Step, Workbench};
use gate_runner::{SourceFiles, Verdict};
use support::workspace_root;

const PROBE: &str = "crates/bn_value/src/gate_probe.rs";
const PROBE_NEXT: &str = "crates/bn_value/src/gate_probe_next.rs";
const RT_PROBE: &str = "crates/bn_rt/src/gate_probe.rs";
const RT_PROBE_NEXT: &str = "crates/bn_rt/src/gate_probe_next.rs";
const LIMITS_PROBE: &str = "crates/bn_limits/src/gate_probe.rs";
const DOCUMENT_PROBE: &str = "language/0.7/gate_probe.md";
const LIBRARY_PROBE: &str = "libraries/bn_distribution/src/gate_probe.rs";

const fn gates(test: &'static str) -> Owner {
    Owner::RustTest {
        target: "gates",
        test,
    }
}

/// The file extensions of an exception list.
const LIST_SUFFIXES: &[&str] = &[".allow", ".allowlist", ".list"];
/// Lists that are not a gate's exceptions, with the reason.
const NOT_GATE_LISTS: &[(&str, &str)] = &[];

/// One exception list and the rule that reads it.
struct Baseline {
    list: &'static str,
    /// The rules a broken entry may be reported under.
    rules: &'static [&'static str],
    owner: Owner,
    violation: &'static [Step],
    /// The line that accepts the violation, and nothing more.
    entry: &'static str,
    /// A line that would accept more than the violation.
    widened: &'static str,
    /// The entry with an empty reason, for a list whose lines carry one.
    reasonless: Option<&'static str>,
    /// The violation plus a new one beside it, and the new one's component.
    adjacent: &'static [Step],
    neighbor: &'static str,
}

const SUPPRESSED: &str = "#[allow(dead_code)]\nfn probe() {}\n";
const LITERAL: &str = "pub const PROBE: &str = \"a gate probe literal\";\n";
const DUPLICATED: &str = "pub const PROBE: &str = \"gate probe literal written in two crates\";\n";
const DUPLICATED_TOO: &str = concat!(
    "pub const PROBE: &str = \"gate probe literal written in two crates\";\n",
    "pub const OTHER: &str = \"second gate probe literal of two crates\";\n",
);
const EXPORT: &str =
    "#[unsafe(no_mangle)]\npub extern \"C\" fn gate_probe_take(text: String) -> i32 {\n    0\n}\n";
const EXPORT_TOO: &str = concat!(
    "#[unsafe(no_mangle)]\npub extern \"C\" fn gate_probe_take(text: String) -> i32 {\n    0\n}\n",
    "#[unsafe(no_mangle)]\npub extern \"C\" fn gate_probe_give(text: String) -> i32 {\n    0\n}\n",
);

/// An export of the runtime that emitted code stops naming.
const UNREACHED: Step = Step::ReplaceAll(RUNTIME_ABI, "bn_rt_console_beep", "gate_probe_beep");
const UNREACHED_TOO: Step = Step::ReplaceAll(RUNTIME_ABI, "bn_rt_console_cls", "gate_probe_cls");
const RUNTIME_ABI: &str = "crates/bn_llvm/src/llvm/runtime_abi.rs";

/// A private-looking ID in parentheses, the cited tier; spelled in two
/// pieces so this file cites nothing itself.
const CITED: &str = concat!("A digest (the ", "GATE-PROBE", "-7 name).\n");
const CITED_TOO: &str = concat!(
    "A digest (the ",
    "GATE-PROBE",
    "-7 name).\nA digest (the ",
    "GATE-PROBE",
    "-8 name).\n",
);

const BASELINES: &[Baseline] = &[
    Baseline {
        list: "tests/suppressions.list",
        rules: &["SUPPRESSIONS"],
        owner: gates("suppressions::every_suppression_is_listed_with_its_reason"),
        violation: &[Step::Write(PROBE, SUPPRESSED)],
        entry: "crates/bn_value/src/gate_probe.rs\tdead_code\ta gate probe\n",
        widened: "crates/bn_value/src\tdead_code\ta gate probe\n",
        reasonless: Some("crates/bn_value/src/gate_probe.rs\tdead_code\t\n"),
        adjacent: &[Step::Write(
            PROBE,
            "#[allow(dead_code)]\nfn probe() {}\n#[allow(unused_mut)]\nfn other() {}\n",
        )],
        neighbor: PROBE,
    },
    Baseline {
        list: "tests/unsafe_locations.list",
        rules: &["UNSAFE-LOCATIONS"],
        owner: gates("unsafe_locations::unsafe_code_lives_only_in_approved_files"),
        violation: &[Step::Write(PROBE, "#![allow(unsafe_code)]\n")],
        entry: "crates/bn_value/src/gate_probe.rs\ta gate probe (2026-12-13)\n",
        widened: "crates/bn_value/src\ta gate probe (2026-12-13)\n",
        reasonless: Some("crates/bn_value/src/gate_probe.rs\t\n"),
        adjacent: &[
            Step::Write(PROBE, "#![allow(unsafe_code)]\n"),
            Step::Write(PROBE_NEXT, "#![allow(unsafe_code)]\n"),
        ],
        neighbor: PROBE_NEXT,
    },
    Baseline {
        list: "tests/text_literals.list",
        rules: &["TEXT-LITERALS"],
        owner: gates("text_literals::production_code_has_no_new_text_literal"),
        violation: &[Step::Write(PROBE, LITERAL)],
        entry: "crates/bn_value/src/gate_probe.rs\tprose\ta gate probe literal\n",
        widened: "crates/bn_value/src/gate_probe.rs\tprose\ta gate probe\n",
        reasonless: None,
        adjacent: &[Step::Write(
            PROBE,
            "pub const PROBE: &str = \"a gate probe literal\";\npub const OTHER: &str = \"another gate probe literal\";\n",
        )],
        neighbor: "another gate probe literal",
    },
    Baseline {
        list: "tests/shared_logic.allow",
        rules: &["SHARED-LOGIC"],
        owner: gates("shared_logic::no_code_is_written_twice_across_crates"),
        violation: &[
            Step::Write(PROBE, DUPLICATED),
            Step::Write(LIMITS_PROBE, DUPLICATED),
        ],
        entry: "literal\tgate probe literal written in two crates\ta gate probe\n",
        widened: "literal\tgate probe literal\ta gate probe\n",
        reasonless: Some("literal\tgate probe literal written in two crates\t\n"),
        adjacent: &[
            Step::Write(PROBE, DUPLICATED_TOO),
            Step::Write(LIMITS_PROBE, DUPLICATED_TOO),
        ],
        neighbor: "second gate probe literal of two crates",
    },
    Baseline {
        list: "tests/public_references.allow",
        rules: &["PUBLIC-REFERENCES"],
        owner: gates("public_references::public_files_cite_no_private_material"),
        violation: &[Step::Write(DOCUMENT_PROBE, CITED)],
        entry: concat!(
            "language/0.7/gate_probe.md\t",
            "GATE-PROBE",
            "-7\ta gate probe\n"
        ),
        widened: concat!("language/0.7\t", "GATE-PROBE", "-7\ta gate probe\n"),
        reasonless: Some(concat!(
            "language/0.7/gate_probe.md\t",
            "GATE-PROBE",
            "-7\t\n"
        )),
        adjacent: &[Step::Write(DOCUMENT_PROBE, CITED_TOO)],
        // The gate names the file, not the literal; the control is clean.
        neighbor: DOCUMENT_PROBE,
    },
    Baseline {
        list: "tests/binding_abi.allow",
        rules: &["BINDING-TABLE-EXPORTS"],
        owner: gates(
            "binding_table::binding_table_library_exports_outside_the_convention_are_listed",
        ),
        violation: &[Step::Write(LIBRARY_PROBE, EXPORT)],
        entry: "libraries/bn_distribution/src/gate_probe.rs\tgate_probe_take\tparameter\n",
        widened: "libraries/bn_distribution/src\tgate_probe_take\tparameter\n",
        reasonless: None,
        adjacent: &[Step::Write(LIBRARY_PROBE, EXPORT_TOO)],
        neighbor: "gate_probe_give",
    },
    Baseline {
        list: "tests/bn_rt_modules.list",
        rules: &["SHARED-CORES-RT-UNLISTED", "SHARED-CORES-RT-STALE"],
        owner: Owner::Script("tests/check-shared-cores.sh"),
        violation: &[Step::Write(RT_PROBE, "pub fn probe() {}\n")],
        entry: "gate_probe.rs\n",
        widened: "gate_probe\n",
        reasonless: None,
        adjacent: &[
            Step::Write(RT_PROBE, "pub fn probe() {}\n"),
            Step::Write(RT_PROBE_NEXT, "pub fn probe() {}\n"),
        ],
        neighbor: "gate_probe_next",
    },
    Baseline {
        list: "tests/abi_exports.list",
        rules: &["ABI-EXPORTS-REACHED"],
        owner: gates("abi_exports::every_bn_rt_export_is_reached_or_listed"),
        violation: &[UNREACHED],
        entry: "bn_rt_console_beep\tpending\ta gate probe\n",
        widened: "bn_rt_console\tpending\ta gate probe\n",
        reasonless: Some("bn_rt_console_beep\tpending\t\n"),
        adjacent: &[UNREACHED, UNREACHED_TOO],
        neighbor: "bn_rt_console_cls",
    },
    Baseline {
        list: "scripts/forbidden-deps.allowlist",
        rules: &["DEPS-BACKEND-FRONTEND", "DEPS-ALLOWLIST-STALE"],
        owner: Owner::Script("scripts/check-forbidden-deps.sh"),
        violation: &[Step::Write(PROBE, "use bn_frontend::ast::Program;\n")],
        entry: "crates/bn_value/src/gate_probe.rs:1:use bn_frontend::ast::Program;\n",
        widened: "crates/bn_value/src/gate_probe.rs:1:use bn_frontend::ast\n",
        reasonless: None,
        adjacent: &[Step::Write(
            PROBE,
            "use bn_frontend::ast::Program;\nuse bn_frontend::ast::Statement;\n",
        )],
        neighbor: "use bn_frontend::ast::Statement",
    },
];

/// The rules of `baseline` the verdict reports, or `Err` naming it.
fn rejected(baseline: &Baseline, verdict: &Verdict) -> Result<(), String> {
    match verdict {
        Verdict::Rejected(rejections)
            if rejections
                .iter()
                .any(|rejection| baseline.rules.contains(&rejection.rule.as_str())) =>
        {
            Ok(())
        }
        other => Err(format!(
            "expected a rejection by {:?}: {other:?}",
            baseline.rules
        )),
    }
}

/// No rule of `baseline` rejects.
fn accepted(baseline: &Baseline, verdict: &Verdict) -> Result<(), String> {
    match verdict {
        Verdict::Clean => Ok(()),
        Verdict::Rejected(rejections)
            if !rejections
                .iter()
                .any(|rejection| baseline.rules.contains(&rejection.rule.as_str())) =>
        {
            Ok(())
        }
        other => Err(format!(
            "the exact entry must accept the violation: {other:?}"
        )),
    }
}

fn with_entries(baseline: &Baseline, steps: &[Step], entries: &[&'static str]) -> Vec<Step> {
    let mut all = steps.to_vec();
    all.extend(
        entries
            .iter()
            .map(|entry| Step::Append(baseline.list, entry)),
    );
    all
}

/// Runs `check` for every row on one workbench and fails once, naming rows.
fn every_baseline(case: &str, check: impl Fn(&Baseline, &mut Workbench) -> Result<(), String>) {
    let mut bench = Workbench::new();
    let failures: Vec<String> = BASELINES
        .iter()
        .filter_map(|baseline| {
            check(baseline, &mut bench)
                .err()
                .map(|problem| format!("{} {case}: {problem}", baseline.list))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_exception_list_is_read_by_one_baseline() {
    let root = workspace_root();
    let files = SourceFiles::list(&root, &["tests", "scripts"]).expect("list the tracked files");
    let lists: Vec<&String> = files
        .iter()
        .filter(|file| LIST_SUFFIXES.iter().any(|suffix| file.ends_with(suffix)))
        .filter(|file| !file.contains("/fixtures/"))
        .collect();
    let mut problems = Vec::new();
    for list in &lists {
        let rows = BASELINES
            .iter()
            .filter(|row| row.list == list.as_str())
            .count();
        let excluded = NOT_GATE_LISTS.iter().any(|(name, _)| name == list);
        if rows + usize::from(excluded) != 1 {
            problems.push(format!("{list}: {rows} baselines, excluded: {excluded}"));
        }
    }
    for name in BASELINES
        .iter()
        .map(|row| row.list)
        .chain(NOT_GATE_LISTS.iter().map(|(name, _)| *name))
    {
        if !lists.iter().any(|list| list.as_str() == name) {
            problems.push(format!("{name}: declared, not a tracked list"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_exact_entry_accepts_its_violation() {
    every_baseline("control", |baseline, bench| {
        accepted(
            baseline,
            &bench.with(
                baseline.owner,
                &with_entries(baseline, baseline.violation, &[baseline.entry]),
            ),
        )
    });
}

#[test]
fn a_duplicate_entry_is_rejected() {
    every_baseline("duplicate", |baseline, bench| {
        rejected(
            baseline,
            &bench.with(
                baseline.owner,
                &with_entries(
                    baseline,
                    baseline.violation,
                    &[baseline.entry, baseline.entry],
                ),
            ),
        )
    });
}

#[test]
fn a_stale_entry_is_rejected() {
    every_baseline("stale", |baseline, bench| {
        rejected(
            baseline,
            &bench.with(
                baseline.owner,
                &with_entries(baseline, &[], &[baseline.entry]),
            ),
        )
    });
}

#[test]
fn a_widened_entry_is_rejected() {
    every_baseline("widened", |baseline, bench| {
        rejected(
            baseline,
            &bench.with(
                baseline.owner,
                &with_entries(baseline, baseline.violation, &[baseline.widened]),
            ),
        )
    });
}

#[test]
fn an_entry_without_its_reason_is_rejected() {
    every_baseline("reasonless", |baseline, bench| match baseline.reasonless {
        None => Ok(()),
        Some(entry) => rejected(
            baseline,
            &bench.with(
                baseline.owner,
                &with_entries(baseline, baseline.violation, &[entry]),
            ),
        ),
    });
}

#[test]
fn a_new_violation_beside_an_accepted_one_is_rejected() {
    every_baseline("adjacent", |baseline, bench| {
        match bench.with(
            baseline.owner,
            &with_entries(baseline, baseline.adjacent, &[baseline.entry]),
        ) {
            Verdict::Rejected(rejections)
                if rejections.iter().any(|rejection| {
                    baseline.rules.contains(&rejection.rule.as_str())
                        && rejection
                            .message
                            .replace('\\', "/")
                            .contains(baseline.neighbor)
                }) =>
            {
                Ok(())
            }
            other => Err(format!(
                "expected {} rejected: {other:?}",
                baseline.neighbor
            )),
        }
    });
}
