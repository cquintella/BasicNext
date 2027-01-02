//! The registered inventory of mandatory repository gates.
//!
//! One row is one independent rule: a check that can reject the real tree.
//! A shell rule is a `gate_reject <ID>` site in its owner script; a Rust rule
//! is the `#[test]` that reads the real tree; a command rule is a line of the
//! pre-tag gate. Every other test of a gate target is a regression case of
//! exactly one row. `tests/gate_index.rs` discovers rules independently and
//! compares both directions.

/// How a row's rule is found in its owner.
#[derive(Clone, Copy, Debug)]
pub enum RuleSite {
    /// `gate_reject <ID>` in the owner shell script.
    Shell,
    /// The named `#[test]` in the owner Rust file.
    RustTest(&'static str),
    /// The exact command line in the pre-tag block of `scripts/test-battery.sh`.
    Command(&'static str),
    /// Not a rule: tests of the gate harness itself (the support code every
    /// rule runs on). They read no tree, so they have no C1–C6 evidence; the
    /// row registers them, so no test of a gate target goes unlisted.
    Harness,
}

/// The six evidence cases every rule needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CaseId {
    /// Accepts a conforming revision.
    C1,
    /// Rejects one known violation for the intended reason.
    C2,
    /// Names the offending component and rule, leaving an unrelated one clean.
    C3,
    /// A new workspace member is included or explicitly excluded.
    C4,
    /// Detects a stale path, exception or registration.
    C5,
    /// Fails when a required input, tool or result is unavailable.
    C6,
}

/// Every case ID, in order.
pub const CASE_IDS: [CaseId; 6] = [
    CaseId::C1,
    CaseId::C2,
    CaseId::C3,
    CaseId::C4,
    CaseId::C5,
    CaseId::C6,
];

/// The executable test that is the evidence of one case.
#[derive(Clone, Copy, Debug)]
pub enum Binding {
    /// The row's own rule test: it runs the production check on the real,
    /// conforming tree (only for a `RuleSite::RustTest` row).
    RuleTest,
    /// A `#[test]` function, named by its file and function.
    Test {
        file: &'static str,
        test: &'static str,
    },
}

/// One registered rule.
#[derive(Clone, Copy, Debug)]
pub struct GateRow {
    pub id: &'static str,
    pub owner: &'static str,
    pub site: RuleSite,
    pub invocation: &'static str,
    pub scope: &'static str,
    pub configuration: &'static str,
    /// Existing regression tests of this rule, by function name, in `owner`
    /// (or in the Rust file that drives `owner` for a shell rule: `driver`).
    pub regressions: &'static [&'static str],
    /// The tests that are this rule's C1–C6 evidence. A missing case is
    /// reported by `tests/gate_cases.rs`; it blocks once the matrix is
    /// enforced.
    pub evidence: &'static [(CaseId, Binding)],
    /// The Rust file whose tests exercise a shell rule; empty for Rust rules.
    pub driver: &'static str,
}

impl GateRow {
    /// This row with its C1–C6 evidence.
    pub const fn with_evidence(self, evidence: &'static [(CaseId, Binding)]) -> Self {
        Self { evidence, ..self }
    }
}

const ARCH_CASES: &str = "tests/gate_arch.rs";

/// The dependency and placement rules share six table-driven cases.
const ARCH_EVIDENCE: &[(CaseId, Binding)] = &[
    (
        CaseId::C1,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c1_the_tracked_tree_is_clean",
        },
    ),
    (
        CaseId::C2,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
        },
    ),
    (
        CaseId::C3,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
        },
    ),
    (
        CaseId::C4,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c4_a_new_member_is_scanned_or_explicitly_out_of_scope",
        },
    ),
    (
        CaseId::C5,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c5_a_stale_exception_configuration_or_registration_is_detected",
        },
    ),
    (
        CaseId::C6,
        Binding::Test {
            file: ARCH_CASES,
            test: "arch_c6_an_unavailable_input_is_a_checker_failure",
        },
    ),
];

const POLICY_CASES: &str = "tests/gate_policy.rs";

/// Every other rule shares the six table-driven cases of the policy target.
const POLICY_EVIDENCE: &[(CaseId, Binding)] = &[
    (
        CaseId::C1,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c1_the_tracked_tree_is_clean",
        },
    ),
    (
        CaseId::C2,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
        },
    ),
    (
        CaseId::C3,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
        },
    ),
    (
        CaseId::C4,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c4_a_new_member_is_scanned_or_explicitly_out_of_scope",
        },
    ),
    (
        CaseId::C5,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c5_a_stale_exception_configuration_or_registration_is_detected",
        },
    ),
    (
        CaseId::C6,
        Binding::Test {
            file: POLICY_CASES,
            test: "policy_c6_an_unavailable_input_is_a_checker_failure",
        },
    ),
];

/// A pre-tag invocation outside this inventory, with the reason.
#[derive(Clone, Copy, Debug)]
pub struct ExcludedInvocation {
    pub target: &'static str,
    pub reason: &'static str,
}

const BATTERY_GATES: &str = "bash scripts/test-battery.sh --gates";
const REPOSITORY: &str = "bash scripts/repository-gates.sh";
const GATES_TARGET: &str = "cargo test --test gates";
const DOC_TARGETS: &str = "cargo test --test doc_isolation --test doc_library_ownership --test doc_modules --test doc_ownership";
/// The C1-C6 cases, the harness and the selection tests, run by the gate battery.
const CASE_TARGETS: &str = "cargo test --test gate_index --test gate_cases --test gate_runner --test gate_arch --test gate_policy --test gate_impact --test gate_mutations --test gate_repeatability --test gate_baselines --test gate_members";

/// A target of the gate battery that holds no rule: its tests are cases of the
/// harness (inventory, evidence, runner, the C1-C6 benches, selection).
const fn harness(
    id: &'static str,
    owner: &'static str,
    scope: &'static str,
    regressions: &'static [&'static str],
) -> GateRow {
    GateRow {
        id,
        owner,
        site: RuleSite::Harness,
        invocation: CASE_TARGETS,
        scope,
        configuration: NONE,
        evidence: &[],
        driver: "",
        regressions,
    }
}
const HOOK: &str = "git commit (scripts/pre-commit, installed by scripts/install-hooks.sh)";
const WHOLE_TREE: &str = "tracked workspace sources";
const NONE: &str = "none";

const SHARED_CORES: &str = "tests/check-shared-cores.sh";
const SHARED_CORES_SCOPE: &str = "src, crates, libraries when present";
const SHARED_CORES_DRIVER: &str = "tests/gates/shared_cores.rs";
const DEPS_CHECKER: &str = "scripts/check-forbidden-deps.sh";
const DEPS_GATE: &str = "tests/check-forbidden-deps.sh";
const DEPS_ALLOWLIST: &str = "scripts/forbidden-deps.allowlist";
const DEPS_DRIVER: &str = "tests/gates/pre_commit.rs";
const VALUE_LAYOUT: &str = "tests/check-value-layout.sh";
const VALUE_SCOPE: &str = "bn_value, bn_ir model, bn_llvm layout, bn_interp sources";
const PRE_COMMIT: &str = "scripts/pre-commit";

const fn shell(
    id: &'static str,
    owner: &'static str,
    scope: &'static str,
    configuration: &'static str,
    driver: &'static str,
    cases: &'static [&'static str],
) -> GateRow {
    GateRow {
        id,
        owner,
        site: RuleSite::Shell,
        invocation: REPOSITORY,
        scope,
        configuration,
        regressions: cases,
        evidence: &[],
        driver,
    }
}

const fn rust(
    id: &'static str,
    owner: &'static str,
    test: &'static str,
    invocation: &'static str,
    scope: &'static str,
    configuration: &'static str,
    cases: &'static [&'static str],
) -> GateRow {
    GateRow {
        id,
        owner,
        site: RuleSite::RustTest(test),
        invocation,
        scope,
        configuration,
        regressions: cases,
        evidence: POLICY_EVIDENCE,
        driver: "",
    }
}

const SHARED_CORES_CASES: &[&str] = &[
    "the_shared_cores_gate_rejects_a_second_arc_mechanism",
    "the_shared_cores_gate_rejects_a_second_env_reader",
    "the_shared_cores_gate_lets_process_control_prepare_a_command_only",
    "the_shared_cores_gate_rejects_a_second_dispatch_worker_pool",
    "the_shared_cores_gate_rejects_duplicated_civil_calendar_arithmetic",
    "the_shared_cores_gate_rejects_duplicated_statistical_reductions",
    "the_shared_cores_gate_rejects_log_writing_outside_bn_core_log",
    "the_shared_cores_gate_keeps_cores_free_of_adapter_facilities",
    "the_shared_cores_gate_ratchets_bn_rt_modules",
];

const HOOK_CASES: &[&str] = &[
    "the_hook_refuses_a_staged_unformatted_file",
    "the_hook_ignores_an_unstaged_unformatted_file_elsewhere",
    "the_hook_reads_the_staged_copy_not_the_working_copy",
    "the_hook_refuses_a_staged_whitespace_error",
];

/// Every registered rule. Cases appear under exactly one row.
pub const GATE_INVENTORY: &[GateRow] = &[
    // Command rules of the pre-tag block.
    GateRow {
        id: "FORMAT",
        owner: "scripts/test-battery.sh",
        site: RuleSite::Command("cargo fmt --all --check"),
        invocation: BATTERY_GATES,
        scope: "every workspace package",
        configuration: "rustfmt defaults, edition from Cargo.toml",
        regressions: &[],
        evidence: POLICY_EVIDENCE,
        driver: "",
    },
    GateRow {
        id: "CLIPPY",
        owner: "scripts/test-battery.sh",
        site: RuleSite::Command("cargo clippy --workspace --all-targets -- -D warnings"),
        invocation: BATTERY_GATES,
        scope: "every workspace package and target",
        configuration: "workspace lints in Cargo.toml",
        regressions: &[],
        evidence: POLICY_EVIDENCE,
        driver: "",
    },
    // tests/check-shared-cores.sh
    shell(
        "SHARED-CORES-SPAWN",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        SHARED_CORES_CASES,
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-NET",
        SHARED_CORES,
        "crates/bn_host_net/src/net",
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-POLICY-STATIC",
        SHARED_CORES,
        "crates/bn_rt/src/policy.rs",
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-POLICY-ENV",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-FS-POLICY",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-ARC",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-HOST-ENV",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-DISPATCH",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-CALENDAR",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-STATISTICS",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-LOG",
        SHARED_CORES,
        SHARED_CORES_SCOPE,
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-ADAPTER",
        SHARED_CORES,
        "crates/bn_core_*",
        NONE,
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-RT-UNLISTED",
        SHARED_CORES,
        "crates/bn_rt/src",
        "tests/bn_rt_modules.list",
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "SHARED-CORES-RT-STALE",
        SHARED_CORES,
        "crates/bn_rt/src",
        "tests/bn_rt_modules.list",
        SHARED_CORES_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    // scripts/check-forbidden-deps.sh, run by tests/check-forbidden-deps.sh
    shell(
        "DEPS-BACKEND-FRONTEND",
        DEPS_CHECKER,
        "every workspace member but the frontend users named in the checker",
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-FRONTEND-RUNTIME",
        DEPS_CHECKER,
        "frontend paths named in the checker",
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-FRONTEND-HOST",
        DEPS_CHECKER,
        "frontend paths named in the checker",
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-INTERP-CAPABILITY",
        DEPS_CHECKER,
        "crates/bn_interp/src",
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-IR-MODEL-W5",
        DEPS_CHECKER,
        "crates/bn_ir/src/model.rs, src/ir/model.rs",
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-ALLOWLIST-STALE",
        DEPS_CHECKER,
        DEPS_ALLOWLIST,
        DEPS_ALLOWLIST,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-SCOPE-STALE",
        DEPS_CHECKER,
        "workspace members and the frontend users",
        "frontend_users in the checker",
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-PATH-SHIM",
        DEPS_CHECKER,
        "crates",
        NONE,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-ORPHAN-PATH",
        DEPS_CHECKER,
        "banned src paths named in the checker",
        NONE,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    // tests/check-forbidden-deps.sh
    shell(
        "DEPS-IR-MODEL-FRONTEND",
        DEPS_GATE,
        "crates/bn_ir/src/model.rs",
        NONE,
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-OPTIONAL-CRATE",
        DEPS_GATE,
        "cargo tree of bnc and bn_rt",
        "Cargo.lock",
        DEPS_DRIVER,
        &["the_cached_dependency_gate_reads_the_staged_manifest_and_keeps_the_lock"],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-RT-SERDE-JSON",
        DEPS_GATE,
        "cargo tree of bn_rt",
        "Cargo.lock",
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    shell(
        "DEPS-RUNTIME-FRONTEND",
        DEPS_GATE,
        "cargo tree of bn_rt, bn_interp, bn_llvm and bn_distribution",
        "Cargo.lock",
        DEPS_DRIVER,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    // tests/check-value-layout.sh
    shell(
        "VALUE-STRING-RECORD",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-POSITIONAL-FIELDS",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-RECORD-VARIANT",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-MEMBER-FIELDREF",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-PATH-FIELDREFS",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-LLVM-LAYOUT",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "VALUE-IR-DEPENDENCY",
        VALUE_LAYOUT,
        VALUE_SCOPE,
        NONE,
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    // cargo-deny policies
    shell(
        "DEPS-ADVISORIES",
        "tests/check-advisories.sh",
        "every workspace member and its dependencies (Cargo.lock)",
        "deny.toml [advisories]",
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    shell(
        "DEPS-LICENSES",
        "tests/check-licenses.sh",
        "every workspace member and its dependencies (Cargo.lock)",
        "deny.toml [licenses]",
        "",
        &[],
    )
    .with_evidence(POLICY_EVIDENCE),
    // scripts/pre-commit
    GateRow {
        invocation: HOOK,
        ..shell(
            "HOOK-FORMAT",
            PRE_COMMIT,
            "staged *.rs files",
            NONE,
            DEPS_DRIVER,
            HOOK_CASES,
        )
        .with_evidence(POLICY_EVIDENCE)
    },
    GateRow {
        invocation: HOOK,
        ..shell(
            "HOOK-WHITESPACE",
            PRE_COMMIT,
            "staged changes",
            NONE,
            DEPS_DRIVER,
            &[],
        )
        .with_evidence(POLICY_EVIDENCE)
    },
    // Rust rules of the gates target.
    rust(
        "ABI-EXPORTS-REACHED",
        "tests/gates/abi_exports.rs",
        "every_bn_rt_export_is_reached_or_listed",
        GATES_TARGET,
        "exports of the bn_rt archive, emitted code and host table",
        "tests/abi_exports.list",
        &[],
    ),
    rust(
        "ABI-SDK-PUBLIC-SERVICES",
        "tests/gates/abi_sdk.rs",
        "standalone_provider_uses_only_public_core_services",
        GATES_TARGET,
        "bn_abi header and SDK imports",
        NONE,
        &[],
    ),
    rust(
        "ABI-SDK-NO-HOST-SYMBOLS",
        "tests/gates/abi_sdk.rs",
        "rust_standalone_providers_embed_no_host_abi_symbols",
        GATES_TARGET,
        "a standalone Rust provider built from the SDK",
        NONE,
        &[],
    ),
    rust(
        "BINDING-TABLE-EXPORTS",
        "tests/gates/binding_table.rs",
        "binding_table_library_exports_outside_the_convention_are_listed",
        GATES_TARGET,
        "library export sources",
        "tests/binding_abi.allow",
        &[
            "binding_table_convention_accepts_every_shape_it_names",
            "binding_table_convention_refuses_a_status_slot_beside_a_string_result",
            "binding_table_convention_refuses_a_bool",
            "binding_table_convention_refuses_a_region_without_an_i64_length",
            "binding_table_convention_refuses_an_out_parameter_before_the_last",
            "binding_table_convention_refuses_an_unknown_out_parameter",
            "binding_table_convention_refuses_a_macro_typed_template",
            "binding_table_allow_list_reports_unlisted_and_stale_lines",
            "binding_table_convention_refuses_every_export_that_is_not_extern_c",
            "binding_table_convention_counts_an_export_it_cannot_read",
        ],
    ),
    rust(
        "BNI-PERF-OBSERVER",
        "tests/gates/bni_performance.rs",
        "bni_performance_instruction_loop_reads_no_observer",
        GATES_TARGET,
        "bn_interp instruction loop",
        NONE,
        &[
            "bni_performance_table",
            "bni_performance_vector_read_is_linear",
            "bni_performance_field_vector_write_is_linear",
            "bni_performance_user_call_is_linear",
            "bni_performance_loop_add_stays_within_budget",
        ],
    ),
    rust(
        "CALLEE-NAMES",
        "tests/gates/callee_names.rs",
        "callee_names_are_not_parsed_in_call_dispatch",
        GATES_TARGET,
        "call dispatch sources",
        NONE,
        &["a_planted_name_parse_is_found"],
    ),
    rust(
        "CATALOG-KEYS",
        "tests/gates/catalog_keys.rs",
        "every_named_text_exists_and_every_entry_is_used",
        GATES_TARGET,
        WHOLE_TREE,
        "catalog files",
        &[],
    ),
    rust(
        "CATALOG-EMBEDDED",
        "tests/gates/catalog_keys.rs",
        "every_catalog_file_is_embedded",
        GATES_TARGET,
        "catalog directory",
        NONE,
        &[],
    ),
    rust(
        "CORE-LIBRARY-NAMES",
        "tests/gates/core_library_names.rs",
        "the_core_names_no_library_that_left_it",
        GATES_TARGET,
        WHOLE_TREE,
        NONE,
        &[],
    ),
    rust(
        "CORE-LIBRARY-DATA",
        "tests/gates/core_library_names.rs",
        "the_core_ships_no_data_of_a_library_that_left_it",
        GATES_TARGET,
        WHOLE_TREE,
        NONE,
        &[],
    ),
    rust(
        "DEPS-BNC-WEB",
        "tests/gates/dependency_gate.rs",
        "bnc_executable_does_not_depend_on_web_runtimes",
        GATES_TARGET,
        "bnc executable",
        NONE,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    rust(
        "DEPS-RUNTIME-WEB",
        "tests/gates/dependency_gate.rs",
        "default_runtime_archive_does_not_depend_on_web_runtimes",
        GATES_TARGET,
        "default runtime archive",
        NONE,
        &[],
    )
    .with_evidence(ARCH_EVIDENCE),
    rust(
        "DISTRIBUTION-PACKAGES",
        "tests/gates/distribution.rs",
        "distribution_builds_only_existing_workspace_packages",
        GATES_TARGET,
        "distribution scripts and workspace members",
        NONE,
        &[],
    ),
    rust(
        "LEDGER-GATES",
        "tests/gates/migration_ledger.rs",
        "migrated_gate_tests_and_grammar_fixtures_match_the_ledger",
        GATES_TARGET,
        "gate tests and grammar fixtures",
        "tests/migration-ledger.csv",
        &[],
    ),
    rust(
        "LEDGER-CRATES",
        "tests/gates/migration_ledger.rs",
        "crate_tests_match_the_ledger",
        GATES_TARGET,
        "crate tests",
        "tests/migration-ledger.csv",
        &[],
    ),
    rust(
        "NO-PYTHON",
        "tests/gates/no_python.rs",
        "the_tree_has_no_python",
        GATES_TARGET,
        WHOLE_TREE,
        NONE,
        &[
            "the_no_python_gate_finds_a_python_file_and_a_python_call",
            "the_no_python_gate_finds_the_audited_spellings",
        ],
    ),
    rust(
        "PANIC-BOUNDARY",
        "tests/gates/panic_boundary.rs",
        "extern_c_entries_enter_the_panic_boundary",
        GATES_TARGET,
        "extern \"C\" entries",
        NONE,
        &["panic_boundary_finds_a_planted_entry"],
    ),
    rust(
        "PUBLIC-REFERENCES",
        "tests/gates/public_references.rs",
        "public_files_cite_no_private_material",
        GATES_TARGET,
        WHOLE_TREE,
        "tests/public_references.allow",
        &[
            "the_scanner_checks_live_tracked_files_after_a_working_tree_deletion",
            "the_scanner_finds_each_private_shape_and_passes_plain_text",
            "the_scanner_finds_the_audited_spellings_and_exempts_only_cited_ones",
            "the_scanner_skips_the_output_of_a_running_build_in_a_copy_without_git",
        ],
    ),
    rust(
        "SHARED-LOGIC",
        "tests/gates/shared_logic.rs",
        "no_code_is_written_twice_across_crates",
        GATES_TARGET,
        "crates",
        "tests/shared_logic.allow",
        &[],
    ),
    rust(
        "SOURCE-SIZE",
        "tests/gates/source_size.rs",
        "source_files_stay_within_their_line_budget",
        GATES_TARGET,
        WHOLE_TREE,
        "line budgets in the gate",
        &["a_planted_long_file_fails_in_every_group"],
    ),
    rust(
        "SPEC-DECISIONS",
        "tests/gates/spec_decisions.rs",
        "every_decision_the_specification_cites_is_in_its_change_log",
        GATES_TARGET,
        "language/0.7",
        NONE,
        &["marker_dates_read_one_and_several_dates_and_nothing_else"],
    ),
    rust(
        "GRAMMAR-UNAMBIGUOUS",
        "tests/gates/grammar_unambiguous.rs",
        "every_valid_fixture_derives_uniquely_under_the_normative_grammar",
        GATES_TARGET,
        "language/0.7",
        NONE,
        &["a_planted_ambiguity_is_rejected_with_a_witness"],
    ),
    rust(
        "LANGUAGE-AUTONOMY",
        "tests/gates/language_autonomy.rs",
        "no_version_of_the_language_cites_the_files_of_another",
        GATES_TARGET,
        "language",
        NONE,
        &["a_citation_of_another_version_is_found_and_other_numbers_are_not"],
    ),
    rust(
        "SUPPRESSIONS",
        "tests/gates/suppressions.rs",
        "every_suppression_is_listed_with_its_reason",
        GATES_TARGET,
        WHOLE_TREE,
        "suppression list in the gate",
        &["an_allow_is_read_on_one_line_or_several"],
    ),
    rust(
        "TEST-LAYOUT",
        "tests/gates/test_layout.rs",
        "unit_tests_live_in_named_files_beside_their_modules",
        GATES_TARGET,
        "crates",
        NONE,
        &[],
    ),
    rust(
        "TEST-PREREQS",
        "tests/gates/test_prereqs.rs",
        "test_prerequisites_are_built_by_one_script",
        GATES_TARGET,
        WHOLE_TREE,
        NONE,
        &[
            "the_one_build_gate_rejects_a_second_prerequisite_build",
            "the_tree_stamp_follows_every_source_change",
            "a_stale_or_missing_build_is_refused",
            "every_override_set_to_a_file_skips_the_stamp",
            "a_source_copy_without_its_own_git_tree_is_not_stamped",
            "an_external_diff_tool_does_not_hide_an_edit",
            "an_edit_inside_an_untracked_nested_repository_counts",
            "a_failed_build_forgets_the_previous_stamp",
            "a_build_beside_another_one_forgets_the_stamp",
        ],
    ),
    harness(
        "HARNESS-INVENTORY",
        "tests/gate_index.rs",
        "the gate inventory against the discovered rules",
        &[
            "the_real_tree_matches_the_inventory",
            "an_unregistered_rule_in_an_existing_runner_fails_with_its_id",
            "a_removed_rule_with_a_surviving_row_fails_with_its_id",
            "an_unregistered_rust_test_and_a_renamed_rule_test_each_fail_with_their_id",
            "an_unregistered_pre_tag_command_fails_with_the_command",
            "a_missing_gate_input_is_a_discovery_failure_not_a_pass",
            "report_invocations",
        ],
    ),
    harness(
        "HARNESS-EVIDENCE",
        "tests/gate_cases.rs",
        "the C1-C6 evidence bindings of every row",
        &[
            "a_complete_row_passes_strict_validation",
            "each_missing_case_fails_with_its_rule_and_case",
            "a_duplicate_mapping_fails",
            "a_binding_matching_zero_tests_fails",
            "a_rule_test_binding_needs_a_rule_test",
            "the_inventory_bindings_resolve",
            "report_missing_cases",
        ],
    ),
    harness(
        "HARNESS-RUNNER",
        "tests/gate_runner.rs",
        "the isolated gate runner and its verdicts",
        &[
            "one_checker_tells_clean_violating_unavailable_and_restored_inputs_apart",
            "a_nonzero_exit_without_a_rule_and_a_rule_with_a_zero_exit_are_checker_failures",
            "a_copy_without_git_lists_the_same_source_files",
            "the_build_folder_of_bnc_is_not_a_source",
            "only_an_untracked_file_may_vanish_while_the_tree_is_copied",
        ],
    ),
    harness(
        "HARNESS-ARCH-CASES",
        "tests/gate_arch.rs",
        "C1-C6 of the dependency and placement rules",
        &[
            "every_architecture_row_has_a_specification",
            "arch_c1_the_tracked_tree_is_clean",
            "arch_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
            "arch_c4_a_new_member_is_scanned_or_explicitly_out_of_scope",
            "arch_c5_a_stale_exception_configuration_or_registration_is_detected",
            "arch_c6_an_unavailable_input_is_a_checker_failure",
        ],
    ),
    harness(
        "HARNESS-POLICY-CASES",
        "tests/gate_policy.rs",
        "C1-C6 of every other rule",
        &[
            "every_rule_row_has_one_specification",
            "policy_c1_the_tracked_tree_is_clean",
            "policy_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component",
            "policy_c4_a_new_member_is_scanned_or_explicitly_out_of_scope",
            "policy_c5_a_stale_exception_configuration_or_registration_is_detected",
            "policy_c6_an_unavailable_input_is_a_checker_failure",
        ],
    ),
    harness(
        "HARNESS-MUTATIONS",
        "tests/gate_mutations.rs",
        "mutants of the gate checkers against their C1-C6 cases",
        &[
            "every_mutated_checker_carries_every_required_kind",
            "each_mutant_parses_and_fails_its_case_after_a_green_control",
            "each_equivalent_mutant_leaves_its_case_green",
        ],
    ),
    harness(
        "HARNESS-REPEATABILITY",
        "tests/gate_repeatability.rs",
        "verdicts across reordered inputs, parallel and serial runs, fresh paths and caches",
        &[
            "reordered_inputs_give_the_same_rules_and_components",
            "parallel_and_serial_runs_from_fresh_paths_agree",
            "a_cold_and_a_warm_build_cache_agree",
            "a_checker_that_names_its_tree_is_told_apart",
        ],
    ),
    harness(
        "HARNESS-MEMBERS",
        "tests/gate_members.rs",
        "the frontend boundary, planted in every workspace member",
        &[
            "every_member_outside_the_frontend_users_is_refused_its_name",
            "no_runtime_member_reaches_the_frontend_through_another_crate",
        ],
    ),
    harness(
        "HARNESS-BASELINES",
        "tests/gate_baselines.rs",
        "the exception lists: duplicate, stale, widened, unexplained entries and adjacent violations",
        &[
            "every_exception_list_is_read_by_one_baseline",
            "the_exact_entry_accepts_its_violation",
            "a_duplicate_entry_is_rejected",
            "a_stale_entry_is_rejected",
            "a_widened_entry_is_rejected",
            "an_entry_without_its_reason_is_rejected",
            "a_new_violation_beside_an_accepted_one_is_rejected",
        ],
    ),
    harness(
        "HARNESS-IMPACT",
        "tests/gate_impact.rs",
        "the changed-package selection of check-change.sh",
        &[
            "a_runtime_only_change_selects_the_root_package_and_every_dependent",
            "a_dependent_added_later_is_selected",
            "an_unreadable_dependency_graph_fails_the_run",
        ],
    ),
    GateRow {
        id: "HARNESS-SUPPORT",
        owner: "tests/gates/test_support.rs",
        site: RuleSite::Harness,
        invocation: GATES_TARGET,
        scope: "tests/support (the bounded process runner and scratch paths)",
        configuration: NONE,
        evidence: &[],
        driver: "",
        regressions: &[
            "every_ignored_child_fixture_is_selected_exactly_once",
            "successful_child_fixture_runs",
            "support_success_child",
            "support_bytes_child",
            "support_input_child",
            "support_failure_child",
            "support_timeout_child",
            "runner_preserves_bytes_and_optional_stdin",
            "runner_retains_nonzero_failure_artifact",
            "runner_kills_and_reaps_a_timeout",
            "temporary_paths_are_unique_and_removed_on_drop",
        ],
    },
    rust(
        "TEXT-LITERALS",
        "tests/gates/text_literals.rs",
        "production_code_has_no_new_text_literal",
        GATES_TARGET,
        WHOLE_TREE,
        NONE,
        &[
            "the_scanner_finds_production_literals_and_skips_test_code",
            "the_scan_reaches_library_sources",
            "direct_expect_and_panic_messages_are_internal_invariants",
        ],
    ),
    rust(
        "UNSAFE-LOCATIONS",
        "tests/gates/unsafe_locations.rs",
        "unsafe_code_lives_only_in_approved_files",
        GATES_TARGET,
        WHOLE_TREE,
        "approved file list in the gate",
        &[
            "the_detector_sees_multi_line_attributes_and_ignores_other_lints",
            "a_module_declared_under_an_allowance_inherits_it",
            "child_module_files_resolve_beside_or_below_their_parent",
        ],
    ),
    // Rust rules of the documentation targets.
    rust(
        "DOC-ISOLATION",
        "tests/doc_isolation.rs",
        "real_core_contracts_resolve_without_siblings",
        DOC_TARGETS,
        "language/0.7 core contracts",
        NONE,
        &["a_sibling_cannot_supply_a_missing_core_contract"],
    ),
    rust(
        "DOC-WEB-ADMISSION",
        "tests/doc_library_ownership.rs",
        "active_core_text_leaves_web_admission_policy_to_the_module",
        DOC_TARGETS,
        "language/0.7 active text",
        NONE,
        &[],
    ),
    rust(
        "DOC-BNDATA-SIGNATURES",
        "tests/doc_library_ownership.rs",
        "core_text_does_not_define_bndata_column_copy_signatures",
        DOC_TARGETS,
        "language/0.7",
        NONE,
        &[],
    ),
    rust(
        "DOC-MODULE-DISTRIBUTION",
        "tests/doc_modules.rs",
        "core_module_instructions_describe_separate_distribution",
        DOC_TARGETS,
        "modules/README.md",
        NONE,
        &[],
    ),
    rust(
        "DOC-MODULE-DISCOVERY",
        "tests/doc_modules.rs",
        "current_spec_leaves_module_discovery_to_its_dedicated_section",
        DOC_TARGETS,
        "language/0.7/0.7.md",
        NONE,
        &[],
    ),
    rust(
        "DOC-OWNERSHIP",
        "tests/doc_ownership.rs",
        "current_core_documentation_respects_its_ownership_boundary",
        DOC_TARGETS,
        "language/0.7, modules/README.md",
        NONE,
        &[
            "history_and_examples_are_allowed",
            "restored_library_rule_reports_its_source_line",
            "a_restored_data_rule_is_reported",
            "sibling_reference_is_reported",
            "absent_input_fails_closed",
        ],
    ),
];

/// Test targets of the pre-tag block that are product suites, not gates.
pub const EXCLUDED_INVOCATIONS: &[ExcludedInvocation] = &[
    ExcludedInvocation {
        target: "codegen",
        reason: "product suite: native code generation",
    },
    ExcludedInvocation {
        target: "frontend",
        reason: "product suite: parser and semantic analysis",
    },
    ExcludedInvocation {
        target: "programs",
        reason: "product suite: CLI snapshots and help text",
    },
];
