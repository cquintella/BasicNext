//! Repeatability of the gate checkers.
//!
//! A gate verdict must depend on the tree alone. The same seeded violations
//! give the same rule IDs, components and verdicts when they are written in
//! another order, when two copies are checked one after the other or at the
//! same time, from two fresh paths, and with a cold or a warm build cache.
//! Rejections are compared as sorted lists with `/` separators: a scanner may
//! report files in any order, but not other files or other rules. Cargo's
//! progress lines are dropped from a cargo report: they depend on the cache
//! and on locks held by other builds, not on the tree.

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

use std::path::Path;

use gate_bench::{Owner, Step, Workbench};
use gate_runner::Verdict;

const FORBIDDEN_DEPS_SCRIPT: &str = "scripts/check-forbidden-deps.sh";
const FORBIDDEN_DEPS: Owner = Owner::Script(FORBIDDEN_DEPS_SCRIPT);
const SHARED_CORES: Owner = Owner::Script("tests/check-shared-cores.sh");
const CLIPPY: Owner = Owner::Clippy {
    rule: "CLIPPY",
    keep: "bn_limits",
    finding: "could not compile",
};
const LIMITS: &str = "crates/bn_limits/src/lib.rs";
const LIMITS_END: &str = "#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod tests;\n";

const FRONTEND_IN_VALUE: Step = Step::Write(
    "crates/bn_value/src/gate_probe.rs",
    "use bn_frontend::ast::Program;\n",
);
const FRONTEND_IN_LIMITS: Step = Step::Write(
    "crates/bn_limits/src/gate_probe.rs",
    "use bn_frontend::ast::Program;\n",
);
const PATH_SHIM: Step = Step::Write(
    "crates/bn_rt/src/gate_probe.rs",
    "#[path = \"../../../src/lib.rs\"]\nmod shim;\n",
);
const SPAWN_IN_VALUE: Step = Step::Write(
    "crates/bn_value/src/gate_spawn.rs",
    "fn run() { std::process::Command::new(\"x\"); }\n",
);
const SPAWN_IN_LIMITS: Step = Step::Write(
    "crates/bn_limits/src/gate_spawn.rs",
    "fn run() { std::process::Command::new(\"x\"); }\n",
);
const CLIPPY_FINDING: Step = Step::Replace(
    LIMITS,
    LIMITS_END,
    concat!(
        "#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod tests;\n",
        "\n/// A probe.\npub fn gate_probe(values: &Vec<u8>) -> usize {\n    values.len()\n}\n"
    ),
);

/// The violations of one checker, in the order they are written.
struct Seeded {
    owner: Owner,
    steps: &'static [Step],
    reordered: &'static [Step],
}

const SEEDED: &[Seeded] = &[
    Seeded {
        owner: FORBIDDEN_DEPS,
        steps: &[FRONTEND_IN_VALUE, FRONTEND_IN_LIMITS, PATH_SHIM],
        reordered: &[PATH_SHIM, FRONTEND_IN_LIMITS, FRONTEND_IN_VALUE],
    },
    Seeded {
        owner: SHARED_CORES,
        steps: &[SPAWN_IN_VALUE, SPAWN_IN_LIMITS],
        reordered: &[SPAWN_IN_LIMITS, SPAWN_IN_VALUE],
    },
];

/// A verdict that no longer depends on the run: the tree's path is cut from
/// every message, separators are `/`, and rejections are sorted.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Clean,
    Rejected(Vec<(String, String)>),
    CheckerFailure(Option<i32>),
}

fn outcome(verdict: &Verdict, root: &Path) -> Outcome {
    match verdict {
        Verdict::Clean => Outcome::Clean,
        Verdict::Rejected(rejections) => {
            // The canonical path first: on macOS it is the temporary path
            // with a `/private` prefix, which cargo prints.
            let mut roots: Vec<String> = std::fs::canonicalize(root)
                .into_iter()
                .chain([root.to_path_buf()])
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect();
            roots.dedup();
            let mut found: Vec<(String, String)> = rejections
                .iter()
                .map(|rejection| {
                    let message = rejection
                        .message
                        .lines()
                        .filter(|line| !cargo_status(line))
                        .collect::<Vec<_>>();
                    // As lines in any order: cargo builds a crate's units in
                    // parallel, so their reports and summaries interleave freely.
                    let mut message = message;
                    message.sort_unstable();
                    let message = message.join("\n").replace('\\', "/");
                    let message = roots
                        .iter()
                        .fold(message, |text, root| text.replace(root.as_str(), "<tree>"));
                    (rejection.rule.clone(), message)
                })
                .collect();
            found.sort();
            Outcome::Rejected(found)
        }
        Verdict::CheckerFailure { status, .. } => Outcome::CheckerFailure(*status),
    }
}

/// Cargo's progress lines (`    Checking x`, `    Blocking waiting for file
/// lock`): a capitalized word right-aligned in twelve columns, then a space.
/// They tell how much was built and who held a lock, not what was found, so
/// a cold and a warm cache, or a busy machine, print different ones.
const CARGO_STATUS_WIDTH: usize = 12;

fn cargo_status(line: &str) -> bool {
    let Some((head, rest)) = line.split_at_checked(CARGO_STATUS_WIDTH) else {
        return false;
    };
    let word = head.trim_start();
    rest.starts_with(' ')
        && !word.is_empty()
        && word.len() < CARGO_STATUS_WIDTH
        && word.starts_with(|c: char| c.is_ascii_uppercase())
        && word.chars().all(|c| c.is_ascii_alphabetic())
}

/// The rejections, which must be there: a comparison of two clean or two
/// failed runs would prove nothing about rule IDs and components.
fn rejected(outcome: &Outcome) -> &[(String, String)] {
    match outcome {
        Outcome::Rejected(found) if !found.is_empty() => found,
        other => panic!("expected rejections: {other:?}"),
    }
}

/// No message names the tree it came from: a component is a tree path.
/// The tree is found by its directory's unique name: Git Bash on Windows prints
/// `C:\\...\\Temp\\x` as `/tmp/x`, so the full path may not appear verbatim.
fn tree_free(verdict: &Verdict, root: &Path) -> Result<(), String> {
    let root = root
        .file_name()
        .expect("a tree directory has a name")
        .to_string_lossy()
        .into_owned();
    match verdict {
        Verdict::Rejected(rejections) => rejections
            .iter()
            .find(|rejection| rejection.message.replace('\\', "/").contains(&root))
            .map_or(Ok(()), |rejection| {
                Err(format!(
                    "{}: names the tree: {}",
                    rejection.rule, rejection.message
                ))
            }),
        other => Err(format!("expected rejections: {other:?}")),
    }
}

#[test]
fn reordered_inputs_give_the_same_rules_and_components() {
    let mut bench = Workbench::new();
    for seeded in SEEDED {
        let first = outcome(&bench.with(seeded.owner, seeded.steps), bench.root());
        let second = outcome(&bench.with(seeded.owner, seeded.reordered), bench.root());
        assert!(rejected(&first).len() >= 2, "{first:?}");
        assert_eq!(first, second, "{:?}", seeded.owner);
    }
}

#[test]
fn parallel_and_serial_runs_from_fresh_paths_agree() {
    let mut left = Workbench::new();
    let mut right = Workbench::new();
    assert_ne!(left.root(), right.root());
    for seeded in SEEDED {
        let serial_left = left.with(seeded.owner, seeded.steps);
        let serial_right = right.with(seeded.owner, seeded.steps);
        let (parallel_left, parallel_right) = std::thread::scope(|scope| {
            let one = scope.spawn(|| left.with(seeded.owner, seeded.steps));
            let two = scope.spawn(|| right.with(seeded.owner, seeded.steps));
            (
                one.join().expect("left run"),
                two.join().expect("right run"),
            )
        });
        for (verdict, root) in [
            (&serial_left, left.root()),
            (&serial_right, right.root()),
            (&parallel_left, left.root()),
            (&parallel_right, right.root()),
        ] {
            tree_free(verdict, root).unwrap_or_else(|problem| panic!("{problem}"));
        }
        let expected = outcome(&serial_left, left.root());
        rejected(&expected);
        assert_eq!(outcome(&serial_right, right.root()), expected);
        assert_eq!(outcome(&parallel_left, left.root()), expected);
        assert_eq!(outcome(&parallel_right, right.root()), expected);
    }
}

#[test]
fn a_cold_and_a_warm_build_cache_agree() {
    // A new workbench has an empty target directory: the first run builds.
    let mut bench = Workbench::new();
    let cold = outcome(&bench.with(CLIPPY, &[CLIPPY_FINDING]), bench.root());
    let warm = outcome(&bench.with(CLIPPY, &[CLIPPY_FINDING]), bench.root());
    assert!(
        rejected(&cold)
            .iter()
            .all(|(rule, message)| rule == "CLIPPY" && message.contains(LIMITS)),
        "{cold:?}"
    );
    assert_eq!(cold, warm);
    let clean_cold = outcome(&Workbench::new().verdict(CLIPPY), Path::new(""));
    let clean_warm = outcome(&bench.verdict(CLIPPY), bench.root());
    assert_eq!(clean_cold, Outcome::Clean);
    assert_eq!(clean_warm, Outcome::Clean);
}

#[test]
fn a_checker_that_names_its_tree_is_told_apart() {
    // The comparison itself: a checker whose message carries the tree's
    // path must fail the fresh-path check, or that check proves nothing.
    let mut bench = Workbench::with_tree_checkers();
    let change = bench
        .mutate(
            FORBIDDEN_DEPS_SCRIPT,
            "forbidden dependency (backend→frontend): $record\"",
            "forbidden dependency (backend→frontend): $repo_root/$record\"",
        )
        .expect("mutate the checker copy");
    let verdict = bench.with(FORBIDDEN_DEPS, &[FRONTEND_IN_VALUE]);
    change.restore().expect("restore the checker copy");
    assert!(tree_free(&verdict, bench.root()).is_err(), "{verdict:?}");
}
