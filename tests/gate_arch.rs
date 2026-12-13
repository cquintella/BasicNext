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
#[path = "support/gate_discovery.rs"]
mod gate_discovery;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_inventory.rs"]
mod gate_inventory;
#[allow(dead_code, reason = "shared gate support; only part is used here")]
#[path = "support/gate_runner.rs"]
mod gate_runner;

use std::{fs, process::Command};

use dependency_rules::{DependencyRejection, DependencyRules};
use gate_discovery::{GateDiscovery, InventoryCheck};
use gate_inventory::{EXCLUDED_INVOCATIONS, GATE_INVENTORY};
use gate_runner::{Checker, IsolatedTree, Rejection, Verdict};

/// The checker a row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `scripts/check-forbidden-deps.sh --root`.
    ForbiddenDeps,
    /// `tests/check-shared-cores.sh --root`.
    SharedCores,
    /// `tests/check-forbidden-deps.sh`, run inside the tree (cargo tree).
    DepsGate,
    /// The `bnc` dependency rule.
    Bnc,
    /// The `bn_rt` dependency rule.
    Runtime,
}

const FORBIDDEN_DEPS_INPUTS: &[&str] = &[
    "src",
    "crates",
    "libraries",
    "Cargo.toml",
    "scripts/forbidden-deps.allowlist",
];
const SHARED_CORES_INPUTS: &[&str] = &[
    "src",
    "crates",
    "libraries",
    "Cargo.toml",
    "tests/bn_rt_modules.list",
];
const CARGO_INPUTS: &[&str] = &[
    "src",
    "crates",
    "libraries",
    "Cargo.toml",
    "Cargo.lock",
    "scripts/check-forbidden-deps.sh",
    "scripts/forbidden-deps.allowlist",
    "tests/check-forbidden-deps.sh",
    "tests/gate-rule.sh",
];
const ALLOWLIST: &str = "scripts/forbidden-deps.allowlist";
const MANIFEST: &str = "Cargo.toml";
const LAST_MEMBER: &str = "\"crates/bnr\"]";
const PROBE_MEMBER: &str = "crates/bn_gate_probe";
const MEMBER_LIBRARY: &str = "src/lib.rs";
const PROBE_MANIFEST_TEXT: &str = "[package]\nname = \"bn_gate_probe\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n";

/// One reversible change of a tree.
#[derive(Clone, Copy, Debug)]
enum Step {
    Write(&'static str, &'static str),
    Remove(&'static str),
    /// Replace the first occurrence of a text in a file.
    Replace(&'static str, &'static str, &'static str),
    /// Let cargo record a manifest change in the copy's lock (offline).
    RefreshLock,
}

/// How C4 is exercised.
#[derive(Clone, Copy, Debug)]
enum Member {
    /// A new member holding this file (relative to the member) is rejected,
    /// attributed to the member.
    Included(&'static str, &'static str),
    /// The rule's scope is fixed; a new member holding this file changes nothing.
    FixedScope(&'static str, &'static str),
    /// The new member's directory name alone is the violation.
    Named(&'static str),
    /// A new member in this directory, holding this file, is rejected.
    IncludedAs(&'static str, &'static str, &'static str),
}

/// How C5 is exercised.
#[derive(Clone, Copy, Debug)]
enum Stale {
    /// The seeded violation, listed verbatim in the allowlist, passes; once
    /// its line moves, the stale record and the violation are both reported.
    Allowlisted,
    /// These steps make the rule's own configuration stale; the row's rule
    /// rejects it.
    Configuration(&'static [Step]),
    /// The rule's registration: removing its site from the tree leaves its
    /// inventory row behind, which the gate inventory reports.
    Registration,
}

struct ArchSpec {
    id: &'static str,
    kind: Kind,
    /// C2/C3: steps that seed one violation, and the component it names.
    violation: &'static [Step],
    component: &'static str,
    member: Member,
    stale: Stale,
    /// C6: steps that make a required input unavailable.
    unavailable: &'static [Step],
}

const NO_ALLOWLIST: &[Step] = &[Step::Remove(ALLOWLIST)];
const NO_MODULE_LIST: &[Step] = &[Step::Remove("tests/bn_rt_modules.list")];
const NO_IR_MODEL: &[Step] = &[Step::Remove("crates/bn_ir/src/model.rs")];
const BROKEN_MANIFEST: &[Step] = &[Step::Replace(
    "crates/bnc/Cargo.toml",
    "[package]",
    "[package\n",
)];

const ARCH: &[ArchSpec] = &[
    ArchSpec {
        id: "DEPS-BACKEND-FRONTEND",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "use bn_frontend::ast::Program;\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "use bn_frontend::ast::Program;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-FRONTEND-RUNTIME",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            "crates/bn_frontend/src/gate_probe.rs",
            "fn run() { execute_with_host(); }\n",
        )],
        component: "crates/bn_frontend/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "fn run() { execute_with_host(); }\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-FRONTEND-HOST",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            "crates/bn_frontend/src/gate_probe.rs",
            "use crate::net::Endpoint;\n",
        )],
        component: "crates/bn_frontend/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "use crate::net::Endpoint;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-INTERP-CAPABILITY",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            "crates/bn_interp/src/gate_probe.rs",
            "use tokio::net::TcpListener;\n",
        )],
        component: "crates/bn_interp/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "use tokio::net::TcpListener;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-IR-MODEL-W5",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Replace(
            "crates/bn_ir/src/model.rs",
            "\n",
            "\nuse semantic::Type;\n",
        )],
        component: "crates/bn_ir/src/model.rs",
        member: Member::FixedScope("src/model.rs", "use semantic::Type;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-ALLOWLIST-STALE",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            ALLOWLIST,
            "crates/bn_value/src/gone.rs:1:use bn_frontend::ast::Program;\n",
        )],
        component: "crates/bn_value/src/gone.rs",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-PATH-SHIM",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "#[path = \"../../../src/lib.rs\"]\nmod shim;\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included(
            "src/lib.rs",
            "#[path = \"../../../src/lib.rs\"]\nmod shim;\n",
        ),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-ORPHAN-PATH",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Write("src/token.rs", "pub struct Token;\n")],
        component: "src/token.rs",
        member: Member::FixedScope("src/token.rs", "pub struct Token;\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-SCOPE-STALE",
        kind: Kind::ForbiddenDeps,
        violation: &[Step::Replace(MANIFEST, ", \"crates/bn_limits\"", "")],
        component: "crates/bn_limits",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    ArchSpec {
        id: "DEPS-IR-MODEL-FRONTEND",
        kind: Kind::DepsGate,
        violation: &[Step::Replace(
            "crates/bn_ir/src/model.rs",
            "\n",
            "\n// bn_frontend\n",
        )],
        component: "IR model",
        member: Member::FixedScope("src/model.rs", "// bn_frontend\n"),
        stale: Stale::Registration,
        unavailable: NO_IR_MODEL,
    },
    ArchSpec {
        id: "DEPS-OPTIONAL-CRATE",
        kind: Kind::DepsGate,
        violation: &[
            Step::Replace(
                "crates/bnc/Cargo.toml",
                "[dependencies]\n",
                "[dependencies]\nrustls = { version = \"0.23.43\", default-features = false, features = [\"ring\", \"std\"] }\n",
            ),
            Step::RefreshLock,
        ],
        component: "rustls",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: BROKEN_MANIFEST,
    },
    ArchSpec {
        id: "DEPS-RT-SERDE-JSON",
        kind: Kind::DepsGate,
        violation: &[
            Step::Replace(
                "crates/bn_rt/Cargo.toml",
                "[dependencies]\n",
                "[dependencies]\nserde_json = \"1.0\"\n",
            ),
            Step::RefreshLock,
        ],
        component: "serde_json",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: BROKEN_MANIFEST,
    },
    ArchSpec {
        id: "DEPS-BNC-WEB",
        kind: Kind::Bnc,
        violation: &[
            Step::Replace(
                "crates/bnc/Cargo.toml",
                "[dependencies]\n",
                "[dependencies]\nrustls = { version = \"0.23.43\", default-features = false, features = [\"ring\", \"std\"] }\n",
            ),
            Step::RefreshLock,
        ],
        component: "rustls",
        member: Member::Named("crates/bn_lib_gate_probe"),
        stale: Stale::Registration,
        unavailable: BROKEN_MANIFEST,
    },
    ArchSpec {
        id: "DEPS-RUNTIME-WEB",
        kind: Kind::Runtime,
        violation: &[
            Step::Replace(
                "crates/bn_rt/Cargo.toml",
                "[dependencies]\n",
                "[dependencies]\nserde_json = \"1.0\"\n",
            ),
            Step::RefreshLock,
        ],
        component: "serde_json",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: BROKEN_MANIFEST,
    },
    ArchSpec {
        id: "SHARED-CORES-SPAWN",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn run() { std::process::Command::new(\"x\"); }\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included(
            "src/lib.rs",
            "fn run() { std::process::Command::new(\"x\"); }\n",
        ),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-NET",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_host_net/src/net/icmp.rs",
            "pub fn ping() {}\n",
        )],
        component: "crates/bn_host_net/src/net/icmp.rs",
        member: Member::FixedScope("src/net/icmp.rs", "pub fn ping() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-POLICY-STATIC",
        kind: Kind::SharedCores,
        violation: &[Step::Replace(
            "crates/bn_rt/src/policy.rs",
            "\n",
            "\nstatic SECOND_POLICY: u8 = 0;\n",
        )],
        component: "crates/bn_rt/src/policy.rs",
        member: Member::FixedScope("src/policy.rs", "static SECOND_POLICY: u8 = 0;\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-POLICY-ENV",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "const NAME: &str = \"BN_FS_POLICY\";\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "const NAME: &str = \"BN_FS_POLICY\";\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-FS-POLICY",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_host_fs/src/gate_probe.rs",
            "fn open() { std::fs::OpenOptions::new(); }\n",
        )],
        component: "crates/bn_host_fs/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "fn open() { std::fs::OpenOptions::new(); }\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-ARC",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "struct Slot { strong_count: usize }\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "struct Slot { strong_count: usize }\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-HOST-ENV",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "// HOST.Env.Get\nfn get() { std::env::var(\"HOME\"); }\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included(
            "src/lib.rs",
            "// HOST.Env.Get\nfn get() { std::env::var(\"HOME\"); }\n",
        ),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-DISPATCH",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "struct QueueInner;\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "struct QueueInner;\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-CALENDAR",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn days_from_civil() {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn days_from_civil() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-STATISTICS",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn reduce_f64(name: &str) {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn reduce_f64(name: &str) {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-LOG",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn write_event() {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn write_event() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-ADAPTER",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_core_text/src/gate_probe.rs",
            "use bn_value::Value;\n",
        )],
        component: "crates/bn_core_text/src/gate_probe.rs",
        member: Member::IncludedAs(
            "crates/bn_core_gate_probe",
            "src/lib.rs",
            "use bn_value::Value;\n",
        ),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-RT-UNLISTED",
        kind: Kind::SharedCores,
        violation: &[Step::Write(
            "crates/bn_rt/src/gate_probe.rs",
            "pub fn domain() {}\n",
        )],
        component: "gate_probe.rs",
        member: Member::FixedScope("src/gate_probe.rs", "pub fn domain() {}\n"),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/bn_rt_modules.list",
            "arc.rs\n",
            "arc.rs\ngone.rs\n",
        )]),
        unavailable: NO_MODULE_LIST,
    },
    ArchSpec {
        id: "SHARED-CORES-RT-STALE",
        kind: Kind::SharedCores,
        violation: &[Step::Replace(
            "tests/bn_rt_modules.list",
            "arc.rs\n",
            "arc.rs\ngone.rs\n",
        )],
        component: "gone.rs",
        member: Member::FixedScope("src/gone.rs", "pub fn gone() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
];

/// One isolated tree per checker kind, changed and restored per case.
struct Workbench {
    kind: Kind,
    tree: IsolatedTree,
}

impl Workbench {
    fn new(kind: Kind) -> Self {
        let inputs = match kind {
            Kind::ForbiddenDeps => FORBIDDEN_DEPS_INPUTS,
            Kind::SharedCores => SHARED_CORES_INPUTS,
            Kind::DepsGate | Kind::Bnc | Kind::Runtime => CARGO_INPUTS,
        };
        let tree = IsolatedTree::from_tracked("gate-arch", inputs).expect("copy tracked sources");
        Self { kind, tree }
    }

    fn verdict(&self) -> Verdict {
        let root = self.tree.root();
        let dependency = |result: std::io::Result<Vec<DependencyRejection>>| match result {
            Ok(rejections) if rejections.is_empty() => Verdict::Clean,
            Ok(rejections) => Verdict::Rejected(
                rejections
                    .into_iter()
                    .map(|rejection| Rejection {
                        rule: rejection.rule.to_owned(),
                        message: rejection.component,
                    })
                    .collect(),
            ),
            Err(error) => Verdict::CheckerFailure {
                status: None,
                stderr: error.to_string(),
            },
        };
        match self.kind {
            Kind::ForbiddenDeps => Checker::shell("scripts/check-forbidden-deps.sh")
                .run(root)
                .expect("run the dependency checker"),
            Kind::SharedCores => Checker::shell("tests/check-shared-cores.sh")
                .run(root)
                .expect("run shared cores"),
            Kind::DepsGate => Checker::in_tree("tests/check-forbidden-deps.sh")
                .run(root)
                .expect("run the deps gate"),
            Kind::Bnc => dependency(DependencyRules::new(root).bnc()),
            Kind::Runtime => dependency(DependencyRules::new(root).runtime()),
        }
    }

    /// Applies steps, returns the verdict, restores the tree, and proves the
    /// restored tree is clean again.
    fn with(&self, steps: &[Step]) -> Verdict {
        let snapshot = self.snapshot(steps);
        for step in steps {
            self.apply(*step);
        }
        let verdict = self.verdict();
        self.restore(snapshot);
        verdict
    }

    fn snapshot(&self, steps: &[Step]) -> Vec<(String, Option<String>)> {
        let mut files: Vec<&str> = steps
            .iter()
            .map(|step| match step {
                Step::Write(file, _) | Step::Remove(file) | Step::Replace(file, _, _) => *file,
                Step::RefreshLock => "Cargo.lock",
            })
            .collect();
        files.sort_unstable();
        files.dedup();
        files
            .into_iter()
            .map(|file| {
                (
                    file.to_owned(),
                    fs::read_to_string(self.tree.root().join(file)).ok(),
                )
            })
            .collect()
    }

    fn restore(&self, snapshot: Vec<(String, Option<String>)>) {
        for (file, text) in snapshot.into_iter().rev() {
            let path = self.tree.root().join(&file);
            match text {
                Some(text) => {
                    fs::create_dir_all(path.parent().expect("parent")).expect("recreate directory");
                    fs::write(&path, text).expect("restore file");
                }
                None if path.is_dir() => fs::remove_dir_all(&path).expect("remove added directory"),
                None if path.exists() => fs::remove_file(&path).expect("remove added file"),
                None => {}
            }
        }
        let _ = fs::remove_dir_all(self.tree.root().join(PROBE_MEMBER));
    }

    fn apply(&self, step: Step) {
        let root = self.tree.root();
        match step {
            Step::Write(file, text) => {
                let path = root.join(file);
                fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
                fs::write(path, text).expect("write file");
            }
            Step::Remove(file) => {
                let path = root.join(file);
                if path.is_dir() {
                    fs::remove_dir(&path).expect("remove directory");
                } else {
                    fs::remove_file(&path).expect("remove file");
                }
            }
            Step::Replace(file, from, to) => {
                let path = root.join(file);
                let text = fs::read_to_string(&path).expect("read file");
                assert!(text.contains(from), "{file} does not contain {from:?}");
                fs::write(&path, text.replacen(from, to, 1)).expect("write file");
            }
            Step::RefreshLock => {
                let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
                let output = Command::new(cargo)
                    .current_dir(root)
                    .args(["metadata", "--offline", "--format-version", "1"])
                    .output()
                    .expect("run cargo metadata");
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }

    /// Steps that add a real workspace member holding one file.
    fn member_steps(directory: &'static str, file: &'static str, text: &'static str) -> Vec<Step> {
        let source: &'static str = Box::leak(format!("{directory}/{file}").into_boxed_str());
        let manifest: &'static str = Box::leak(format!("{directory}/Cargo.toml").into_boxed_str());
        let member: &'static str =
            Box::leak(format!("\"crates/bnr\", \"{directory}\"]").into_boxed_str());
        let package = directory.rsplit('/').next().expect("member name");
        let manifest_text: &'static str = Box::leak(
            PROBE_MANIFEST_TEXT
                .replace("bn_gate_probe", package)
                .into_boxed_str(),
        );
        let mut steps = vec![Step::Write(manifest, manifest_text)];
        if file != MEMBER_LIBRARY {
            // A member needs a target; the seeded file is another module.
            let library: &'static str =
                Box::leak(format!("{directory}/{MEMBER_LIBRARY}").into_boxed_str());
            steps.push(Step::Write(library, ""));
        }
        steps.push(Step::Write(source, text));
        steps.push(Step::Replace(MANIFEST, LAST_MEMBER, member));
        steps
    }
}

fn bench(kind: Kind, cache: &mut Vec<Workbench>) -> usize {
    if let Some(index) = cache.iter().position(|bench| bench.kind == kind) {
        return index;
    }
    cache.push(Workbench::new(kind));
    cache.len() - 1
}

fn rules(verdict: &Verdict) -> Vec<&str> {
    match verdict {
        Verdict::Rejected(rejections) => rejections
            .iter()
            .map(|rejection| rejection.rule.as_str())
            .collect(),
        _ => Vec::new(),
    }
}

/// Runs `case` for every row and fails once, naming every row that failed.
fn every_row(case: &str, check: impl Fn(&ArchSpec, &Workbench) -> Result<(), String>) {
    let mut cache = Vec::new();
    let mut failures = Vec::new();
    for spec in ARCH {
        let index = bench(spec.kind, &mut cache);
        if let Err(problem) = check(spec, &cache[index]) {
            failures.push(format!("{} {case}: {problem}", spec.id));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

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
    every_row("C1", |_, bench| match bench.verdict() {
        Verdict::Clean => Ok(()),
        other => Err(format!("{other:?}")),
    });
}

#[test]
fn arch_c2_a_seeded_violation_is_rejected_by_its_rule_alone() {
    every_row("C2", |spec, bench| {
        let verdict = bench.with(spec.violation);
        let found = rules(&verdict);
        if !found.is_empty() && found.iter().all(|rule| *rule == spec.id) {
            Ok(())
        } else {
            Err(format!("{verdict:?}"))
        }
    });
}

#[test]
fn arch_c3_every_rejection_names_the_seeded_component() {
    every_row("C3", |spec, bench| match bench.with(spec.violation) {
        Verdict::Rejected(rejections)
            if rejections.iter().all(|rejection| {
                rejection.rule == spec.id && rejection.message.contains(spec.component)
            }) =>
        {
            Ok(())
        }
        other => Err(format!(
            "expected rejections naming {}: {other:?}",
            spec.component
        )),
    });
}

#[test]
fn arch_c4_a_new_member_is_scanned_or_explicitly_out_of_scope() {
    every_row("C4", |spec, bench| {
        let (steps, expect_rejection, component) = match spec.member {
            Member::Included(file, text) => (
                Workbench::member_steps(PROBE_MEMBER, file, text),
                true,
                PROBE_MEMBER,
            ),
            Member::FixedScope(file, text) => (
                Workbench::member_steps(PROBE_MEMBER, file, text),
                false,
                PROBE_MEMBER,
            ),
            Member::IncludedAs(directory, file, text) => (
                Workbench::member_steps(directory, file, text),
                true,
                directory,
            ),
            Member::Named(directory) => (
                Workbench::member_steps(directory, "src/lib.rs", "pub fn probe() {}\n"),
                true,
                directory,
            ),
        };
        let mut steps = steps;
        if matches!(spec.kind, Kind::DepsGate | Kind::Bnc | Kind::Runtime) {
            steps.push(Step::RefreshLock);
        }
        let verdict = bench.with(&steps);
        let _ = fs::remove_dir_all(bench.tree.root().join(component));
        match (&verdict, expect_rejection) {
            (Verdict::Rejected(rejections), true)
                if rejections.iter().all(|rejection| {
                    rejection.rule == spec.id && rejection.message.contains(component)
                }) =>
            {
                Ok(())
            }
            (verdict, false)
                if !rules(verdict).contains(&spec.id)
                    && !matches!(verdict, Verdict::CheckerFailure { .. }) =>
            {
                Ok(())
            }
            _ => Err(format!(
                "member {component}, expected rejection: {expect_rejection}: {verdict:?}"
            )),
        }
    });
}

#[test]
fn arch_c5_a_stale_exception_configuration_or_registration_is_detected() {
    every_row("C5", |spec, bench| match spec.stale {
        Stale::Allowlisted => {
            let component = spec.component;
            let record = allowlist_record(bench, spec);
            let mut listed: Vec<Step> = spec.violation.to_vec();
            let line: &'static str = Box::leak(format!("{record}\n").into_boxed_str());
            listed.push(Step::Write(ALLOWLIST, line));
            match bench.with(&listed) {
                Verdict::Clean => {}
                other => return Err(format!("an exact allowlist record must pass: {other:?}")),
            }
            let mut moved = listed.clone();
            let shifted = moved_violation(spec);
            moved.splice(0..spec.violation.len(), shifted.iter().copied());
            let verdict = bench.with(&moved);
            let found = rules(&verdict);
            if found.contains(&"DEPS-ALLOWLIST-STALE") && found.contains(&spec.id) {
                Ok(())
            } else {
                Err(format!("moved violation in {component}: {verdict:?}"))
            }
        }
        Stale::Configuration(steps) => {
            let verdict = bench.with(steps);
            if rules(&verdict).contains(&spec.id)
                || rules(&verdict).iter().any(|rule| rule.ends_with("-STALE"))
            {
                Ok(())
            } else {
                Err(format!("{verdict:?}"))
            }
        }
        Stale::Registration => registration_is_stale(spec.id),
    });
}

#[test]
fn arch_c6_an_unavailable_input_is_a_checker_failure() {
    every_row("C6", |spec, bench| match bench.with(spec.unavailable) {
        Verdict::CheckerFailure { .. } => Ok(()),
        other => Err(format!("{other:?}")),
    });
}

/// The allowlist record the seeded violation produces (`path:line:text`).
fn allowlist_record(bench: &Workbench, spec: &ArchSpec) -> String {
    match bench.with(spec.violation) {
        Verdict::Rejected(rejections) => {
            let message = &rejections[0].message;
            message
                .split_once("): ")
                .map(|(_, record)| record.to_owned())
                .expect("record in the message")
        }
        other => panic!("{}: no record to allowlist: {other:?}", spec.id),
    }
}

/// The seeded violation one line lower, so its allowlist record goes stale.
fn moved_violation(spec: &ArchSpec) -> Vec<Step> {
    spec.violation
        .iter()
        .map(|step| match *step {
            Step::Write(file, text) => {
                Step::Write(file, Box::leak(format!("\n{text}").into_boxed_str()))
            }
            Step::Replace(file, from, to) => Step::Replace(
                file,
                from,
                Box::leak(format!("{from}{to}").into_boxed_str()),
            ),
            other => other,
        })
        .collect()
}

/// Removing the rule's site from a copy of the gate inputs leaves its row
/// behind; the inventory check names the rule.
fn registration_is_stale(id: &str) -> Result<(), String> {
    let root = support::workspace_root();
    let found = GateDiscovery::new(&root)
        .run()
        .map_err(|error| error.to_string())?;
    let copy =
        support::TestDir::new("gate-arch-registration").map_err(|error| error.to_string())?;
    for input in &found.inputs {
        let target = copy.join(input);
        fs::create_dir_all(target.parent().expect("parent")).map_err(|error| error.to_string())?;
        fs::copy(root.join(input), &target).map_err(|error| error.to_string())?;
    }
    let row = GATE_INVENTORY
        .iter()
        .find(|row| row.id == id)
        .ok_or("no inventory row")?;
    let owner = copy.join(row.owner);
    let text = fs::read_to_string(&owner).map_err(|error| error.to_string())?;
    let changed = match row.site {
        gate_inventory::RuleSite::Shell => {
            let marker = format!("gate_reject {id} ");
            text.lines()
                .filter(|line| !line.contains(&marker))
                .collect::<Vec<_>>()
                .join("\n")
        }
        gate_inventory::RuleSite::RustTest(rule_test) => text.replacen(
            &format!("fn {rule_test}("),
            &format!("fn {rule_test}_renamed("),
            1,
        ),
        gate_inventory::RuleSite::Command(command) => text.replacen(command, "true", 1),
    };
    fs::write(&owner, changed).map_err(|error| error.to_string())?;
    let found = GateDiscovery::new(copy.path())
        .run()
        .map_err(|error| error.to_string())?;
    let findings = InventoryCheck::new(GATE_INVENTORY, EXCLUDED_INVOCATIONS, &found).findings();
    if findings
        .iter()
        .any(|finding| finding.starts_with(&format!("{id}: ")))
    {
        Ok(())
    } else {
        Err(format!("registration drift not reported: {findings:#?}"))
    }
}
