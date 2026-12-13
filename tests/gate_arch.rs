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

use gate_bench::{GateSpec, Member, Owner, Stale, Step, Unavailable};
use gate_inventory::GATE_INVENTORY;

const FORBIDDEN_DEPS: Owner = Owner::Script("scripts/check-forbidden-deps.sh");
const SHARED_CORES: Owner = Owner::Script("tests/check-shared-cores.sh");
/// Runs inside the tree: it calls `cargo tree` there.
const DEPS_GATE: Owner = Owner::InTree("tests/check-forbidden-deps.sh");
const ALLOWLIST: &str = "scripts/forbidden-deps.allowlist";
const MANIFEST: &str = "Cargo.toml";

const NO_ALLOWLIST: Unavailable = Unavailable::Steps(&[Step::Remove(ALLOWLIST)]);
const NO_MODULE_LIST: Unavailable = Unavailable::Steps(&[Step::Remove("tests/bn_rt_modules.list")]);
const NO_IR_MODEL: Unavailable = Unavailable::Steps(&[Step::Remove("crates/bn_ir/src/model.rs")]);
const BROKEN_MANIFEST: Unavailable = Unavailable::Steps(&[Step::Replace(
    "crates/bnc/Cargo.toml",
    "[package]",
    "[package\n",
)]);

const ARCH: &[GateSpec] = &[
    GateSpec {
        id: "DEPS-BACKEND-FRONTEND",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "use bn_frontend::ast::Program;\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "use bn_frontend::ast::Program;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-FRONTEND-RUNTIME",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write(
            "crates/bn_frontend/src/gate_probe.rs",
            "fn run() { execute_with_host(); }\n",
        )],
        component: "crates/bn_frontend/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "fn run() { execute_with_host(); }\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-FRONTEND-HOST",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write(
            "crates/bn_frontend/src/gate_probe.rs",
            "use crate::net::Endpoint;\n",
        )],
        component: "crates/bn_frontend/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "use crate::net::Endpoint;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-INTERP-CAPABILITY",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write(
            "crates/bn_interp/src/gate_probe.rs",
            "use tokio::net::TcpListener;\n",
        )],
        component: "crates/bn_interp/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "use tokio::net::TcpListener;\n"),
        stale: Stale::Allowlisted,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-IR-MODEL-W5",
        owner: FORBIDDEN_DEPS,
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
    GateSpec {
        id: "DEPS-ALLOWLIST-STALE",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write(
            ALLOWLIST,
            "crates/bn_value/src/gone.rs:1:use bn_frontend::ast::Program;\n",
        )],
        component: "crates/bn_value/src/gone.rs",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-PATH-SHIM",
        owner: FORBIDDEN_DEPS,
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
    GateSpec {
        id: "DEPS-ORPHAN-PATH",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Write("src/token.rs", "pub struct Token;\n")],
        component: "src/token.rs",
        member: Member::FixedScope("src/token.rs", "pub struct Token;\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-SCOPE-STALE",
        owner: FORBIDDEN_DEPS,
        violation: &[Step::Replace(MANIFEST, ", \"crates/bn_limits\"", "")],
        component: "crates/bn_limits",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_ALLOWLIST,
    },
    GateSpec {
        id: "DEPS-IR-MODEL-FRONTEND",
        owner: DEPS_GATE,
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
    GateSpec {
        id: "DEPS-OPTIONAL-CRATE",
        owner: DEPS_GATE,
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
    GateSpec {
        id: "DEPS-RT-SERDE-JSON",
        owner: DEPS_GATE,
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
    GateSpec {
        id: "DEPS-BNC-WEB",
        owner: Owner::Bnc,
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
    GateSpec {
        id: "DEPS-RUNTIME-WEB",
        owner: Owner::Runtime,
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
    GateSpec {
        id: "SHARED-CORES-SPAWN",
        owner: SHARED_CORES,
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
    GateSpec {
        id: "SHARED-CORES-NET",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_host_net/src/net/icmp.rs",
            "pub fn ping() {}\n",
        )],
        component: "crates/bn_host_net/src/net/icmp.rs",
        member: Member::FixedScope("src/net/icmp.rs", "pub fn ping() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-POLICY-STATIC",
        owner: SHARED_CORES,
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
    GateSpec {
        id: "SHARED-CORES-POLICY-ENV",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "const NAME: &str = \"BN_FS_POLICY\";\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "const NAME: &str = \"BN_FS_POLICY\";\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-FS-POLICY",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_host_fs/src/gate_probe.rs",
            "fn open() { std::fs::OpenOptions::new(); }\n",
        )],
        component: "crates/bn_host_fs/src/gate_probe.rs",
        member: Member::FixedScope("src/lib.rs", "fn open() { std::fs::OpenOptions::new(); }\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-ARC",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "struct Slot { strong_count: usize }\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "struct Slot { strong_count: usize }\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-HOST-ENV",
        owner: SHARED_CORES,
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
    GateSpec {
        id: "SHARED-CORES-DISPATCH",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "struct QueueInner;\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "struct QueueInner;\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-CALENDAR",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn days_from_civil() {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn days_from_civil() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-STATISTICS",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn reduce_f64(name: &str) {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn reduce_f64(name: &str) {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-LOG",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe.rs",
            "fn write_event() {}\n",
        )],
        component: "crates/bn_value/src/gate_probe.rs",
        member: Member::Included("src/lib.rs", "fn write_event() {}\n"),
        stale: Stale::Registration,
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-ADAPTER",
        owner: SHARED_CORES,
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
    GateSpec {
        id: "SHARED-CORES-RT-UNLISTED",
        owner: SHARED_CORES,
        violation: &[Step::Write(
            "crates/bn_rt/src/gate_probe.rs",
            "pub fn domain() {}\n",
        )],
        component: "gate_probe.rs",
        member: Member::FixedScope("src/gate_probe.rs", "pub fn domain() {}\n"),
        stale: Stale::ReportedBy(
            "SHARED-CORES-RT-STALE",
            &[Step::Replace(
                "tests/bn_rt_modules.list",
                "arc.rs\n",
                "arc.rs\ngone.rs\n",
            )],
        ),
        unavailable: NO_MODULE_LIST,
    },
    GateSpec {
        id: "SHARED-CORES-RT-STALE",
        owner: SHARED_CORES,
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
