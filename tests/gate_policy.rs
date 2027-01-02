//! C1–C6 for every core rule outside the dependency and placement rows.
//!
//! Each row below names the rule's production checker (a shell script, a
//! cargo command, the pre-commit hook, or the `#[test]` that reads the tree)
//! and the reversible changes that exercise it. The engine in
//! `support/gate_bench.rs` runs each case on an isolated copy of the tracked
//! tree: C1 the tracked tree is clean; C2 a seeded violation is rejected by
//! that rule alone; C3 every rejection names the seeded component; C4 a new
//! workspace member is scanned, or the rule's fixed scope ignores it; C5 a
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
use gate_inventory::{GATE_INVENTORY, RuleSite};

/// A new, unlinked source file of an existing crate: directory scans read it.
const PROBE: &str = "crates/bn_value/src/gate_probe.rs";
const PROBE_HELPERS: &str = "crates/bn_value/src/gate_probe_helpers.rs";
const LIMITS: &str = "crates/bn_limits/src/lib.rs";
const LIMITS_END: &str = "#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod tests;\n";
const LIMITS_MANIFEST: &str = "crates/bn_limits/Cargo.toml";
const DEPENDENCIES: &str = "[dependencies]\n";
const VALUE: &str = "crates/bn_value/src/lib.rs";
const IR_MODEL: &str = "crates/bn_ir/src/model.rs";
const RUNTIME_ABI: &str = "crates/bn_llvm/src/llvm/runtime_abi.rs";
const LLVM_LAYOUT: &str = "crates/bn_llvm/src/llvm/layout.rs";
const SPEC: &str = "language/0.7/0.7.md";
const HOST_NET: &str = "language/0.7/host-net.md";
const MODULES: &str = "modules/README.md";
const DENY: &str = "deny.toml";
const INSTRUCTION_LOOP: &str = "crates/bn_interp/src/executor/functions.rs";
const LOOP_START: &str = "for (index, instruction) in current.instructions";
const SHAPES: &str = "libraries/bn_distribution/abi_c/shapes.c";
const SHAPES_IMPORT: &str = "char *bn_rt_cstr_copy(const char *text);";
const REPORT: &str = "crates/bn_abi/src/report.rs";
const REPORT_USE: &str = "\nuse crate::bn_ctx;\n";
const LEDGER: &str = "tests/migration-ledger.csv";
const PROBE_MANIFEST: &str = "crates/bn_gate_probe/Cargo.toml";
const PROBE_LIBRARY: &str = "crates/bn_gate_probe/src/lib.rs";

const VALUE_LAYOUT: Owner = Owner::Script("tests/check-value-layout.sh");
const ADVISORIES: Owner = Owner::InTree("tests/check-advisories.sh");
const LICENSES: Owner = Owner::InTree("tests/check-licenses.sh");

const fn gates(test: &'static str) -> Owner {
    Owner::RustTest {
        target: "gates",
        test,
    }
}

const NO_VALUE: Unavailable = Unavailable::Steps(&[Step::Remove(VALUE)]);
const NO_SPEC: Unavailable = Unavailable::Steps(&[Step::Remove(SPEC)]);
const NO_HOST_NET: Unavailable = Unavailable::Steps(&[Step::Remove(HOST_NET)]);
const NO_MODULES: Unavailable = Unavailable::Steps(&[Step::Remove(MODULES)]);
const NO_DENY: Unavailable = Unavailable::Steps(&[Step::Remove(DENY)]);
const NO_LEDGER: Unavailable = Unavailable::Steps(&[Step::Remove(LEDGER)]);

const NO_GATE_HELPER: Unavailable = Unavailable::Steps(&[Step::Remove("tests/gate-rule.sh")]);
const NO_MANIFEST: Unavailable = Unavailable::Steps(&[Step::Remove("Cargo.toml")]);
const UNFORMATTED: &str = "fn   gate_probe( ) {   }\n";
const LINTED: &str =
    "/// A probe.\npub fn gate_probe(values: &Vec<u8>) -> usize {\n    values.len()\n}\n";
const PROBE_EXPORT: &str =
    "#[unsafe(no_mangle)]\npub extern \"C\" fn gate_probe_take(text: String) -> i32 {\n    0\n}\n";
const CATALOG_CALL: &str =
    "fn probe() {\n    bn_catalog::text(\"cli\", \"gate_probe_missing\");\n}\n";
const DUPLICATED: &str = "pub const PROBE: &str = \"gate probe literal written in two crates\";\n";
const UNLEDGERED: &str = "#[test]\nfn gate_probe_unledgered() {}\n";
const PYTHON: &str = "print(1)\n";
/// A citation the public-reference scanner reports; split so this file
/// does not cite it.
const CITATION: &str = concat!("Known issue ", "61\n");

const fn value_rule(
    id: &'static str,
    violation: &'static [Step],
    component: &'static str,
) -> GateSpec {
    GateSpec {
        id,
        owner: VALUE_LAYOUT,
        violation,
        component,
        member: Member::FixedScope("src/lib.rs", "type Record = HashMap<String, Value>;\n"),
        stale: Stale::Registration,
        unavailable: NO_VALUE,
    }
}

const fn document_rule(
    id: &'static str,
    test: &'static str,
    target: &'static str,
    violation: &'static [Step],
    component: &'static str,
    unavailable: Unavailable,
) -> GateSpec {
    GateSpec {
        id,
        owner: Owner::RustTest { target, test },
        violation,
        component,
        member: Member::FixedScope("README.md", "Probe.\n"),
        stale: Stale::Registration,
        unavailable,
    }
}

/// Commands, the hook and the shell rules.
const COMMAND_AND_SHELL: &[GateSpec] = &[
    GateSpec {
        id: "FORMAT",
        owner: Owner::Cargo {
            rule: "FORMAT",
            args: &["fmt", "--all", "--check"],
            finding: "Diff in ",
        },
        violation: &[Step::Replace(
            LIMITS,
            LIMITS_END,
            concat!(
                "#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod tests;\n",
                "\nfn   gate_probe( ) {   }\n"
            ),
        )],
        component: LIMITS,
        member: Member::Included("src/lib.rs", UNFORMATTED),
        stale: Stale::Registration,
        unavailable: NO_MANIFEST,
    },
    GateSpec {
        id: "CLIPPY",
        owner: Owner::Clippy {
            rule: "CLIPPY",
            keep: "bn_limits",
            finding: "could not compile",
        },
        violation: &[Step::Replace(
            LIMITS,
            LIMITS_END,
            concat!(
                "#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod tests;\n",
                "\n/// A probe.\npub fn gate_probe(values: &Vec<u8>) -> usize {\n    values.len()\n}\n"
            ),
        )],
        component: LIMITS,
        member: Member::Included("src/lib.rs", LINTED),
        stale: Stale::Registration,
        unavailable: NO_MANIFEST,
    },
    GateSpec {
        id: "HOOK-FORMAT",
        owner: Owner::Hook,
        violation: &[Step::Write(PROBE, UNFORMATTED)],
        component: PROBE,
        member: Member::Included("src/lib.rs", UNFORMATTED),
        stale: Stale::Registration,
        unavailable: NO_GATE_HELPER,
    },
    GateSpec {
        id: "HOOK-WHITESPACE",
        owner: Owner::Hook,
        violation: &[Step::Write("language/0.7/gate_probe.md", "Probe. \n")],
        component: "language/0.7/gate_probe.md",
        member: Member::Included("README.md", "Probe. \n"),
        stale: Stale::Registration,
        unavailable: NO_GATE_HELPER,
    },
    value_rule(
        "VALUE-STRING-RECORD",
        &[Step::Write(
            "crates/bn_interp/src/gate_probe.rs",
            "type Record = HashMap<String, Value>;\n",
        )],
        "crates/bn_interp/src/gate_probe.rs",
    ),
    value_rule(
        "VALUE-POSITIONAL-FIELDS",
        &[Step::Replace(
            VALUE,
            "    fields: Arc<Vec<Value>>,",
            "    fields: Vec<Value>,",
        )],
        VALUE,
    ),
    value_rule(
        "VALUE-RECORD-VARIANT",
        &[Step::Replace(
            VALUE,
            "        record: RecordValue,",
            "        record: RecordData,",
        )],
        VALUE,
    ),
    value_rule(
        "VALUE-MEMBER-FIELDREF",
        &[Step::ReplaceAll(
            IR_MODEL,
            "field: Option<FieldRef>",
            "field: Option<String>",
        )],
        IR_MODEL,
    ),
    value_rule(
        "VALUE-PATH-FIELDREFS",
        &[Step::ReplaceAll(
            IR_MODEL,
            "fields: Option<Vec<FieldRef>>",
            "fields: Option<Vec<String>>",
        )],
        IR_MODEL,
    ),
    value_rule(
        "VALUE-LLVM-LAYOUT",
        &[Step::Replace(
            LLVM_LAYOUT,
            "\n",
            "\n// Instruction::FieldInit\n",
        )],
        LLVM_LAYOUT,
    ),
    value_rule(
        "VALUE-IR-DEPENDENCY",
        &[Step::Replace(
            "crates/bn_value/Cargo.toml",
            DEPENDENCIES,
            "[dependencies]\nbn_ir = { path = \"../bn_ir\" }\n",
        )],
        "crates/bn_value/Cargo.toml",
    ),
    GateSpec {
        id: "DEPS-ADVISORIES",
        owner: ADVISORIES,
        violation: &[
            Step::Replace(
                LIMITS_MANIFEST,
                DEPENDENCIES,
                concat!(
                    "[dependencies]\n",
                    "crypto-bigint = { version = \"=0.5.5\", default-features = false }\n"
                ),
            ),
            Step::RefreshLock,
        ],
        component: "crypto-bigint",
        member: Member::Scanned(
            &[Step::Write(
                PROBE_MANIFEST,
                concat!(
                    "[package]\nname = \"bn_gate_probe\"\nversion.workspace = true\n",
                    "edition.workspace = true\npublish = false\n\n[dependencies]\n",
                    "crypto-bigint = { version = \"=0.5.5\", default-features = false }\n"
                ),
            )],
            "crypto-bigint",
        ),
        stale: Stale::Configuration(&[Step::Replace(
            DENY,
            "ignore = []",
            "ignore = [\"RUSTSEC-2026-0459\"]",
        )]),
        unavailable: NO_DENY,
    },
    GateSpec {
        id: "DEPS-LICENSES",
        owner: LICENSES,
        violation: &[
            Step::Replace(
                LIMITS_MANIFEST,
                DEPENDENCIES,
                concat!("[dependencies]\n", "foldhash = \"=0.1.5\"\n"),
            ),
            Step::RefreshLock,
        ],
        component: "foldhash",
        member: Member::Scanned(
            &[Step::Write(
                PROBE_MANIFEST,
                concat!(
                    "[package]\nname = \"bn_gate_probe\"\nversion.workspace = true\n",
                    "edition.workspace = true\npublish = false\n\n[dependencies]\n",
                    "foldhash = \"=0.1.5\"\n"
                ),
            )],
            "foldhash",
        ),
        stale: Stale::Configuration(&[Step::Replace(
            DENY,
            "    \"Unlicense\",\n",
            "    \"Unlicense\",\n    \"ISC\",\n",
        )]),
        unavailable: NO_DENY,
    },
];

/// Rules of the `gates` target that read the tree.
const TREE_RULES: &[GateSpec] = &[
    GateSpec {
        id: "ABI-EXPORTS-REACHED",
        owner: gates("abi_exports::every_bn_rt_export_is_reached_or_listed"),
        violation: &[Step::ReplaceAll(
            RUNTIME_ABI,
            "bn_rt_console_beep",
            "gate_probe_beep",
        )],
        component: "bn_rt_console_beep",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Configuration(&[Step::Append(
            "tests/abi_exports.list",
            "bn_rt_gate_probe\tpending\ta gate probe\n",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/abi_exports.list")]),
    },
    GateSpec {
        id: "ABI-SDK-PUBLIC-SERVICES",
        owner: gates("abi_sdk::standalone_provider_uses_only_public_core_services"),
        violation: &[Step::Replace(
            SHAPES,
            SHAPES_IMPORT,
            concat!(
                "char *bn_rt_cstr_copy(const char *text);\n",
                "int32_t bn_rt_gate_probe(void);\n",
                "int32_t bn_abi_shapes_gate_probe(void) { return bn_rt_gate_probe(); }"
            ),
        )],
        component: "bn_rt_gate_probe",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove(SHAPES)]),
    },
    GateSpec {
        id: "ABI-SDK-NO-HOST-SYMBOLS",
        owner: gates("abi_sdk::rust_standalone_providers_embed_no_host_abi_symbols"),
        violation: &[Step::Replace(
            REPORT,
            REPORT_USE,
            concat!(
                "\nuse crate::bn_ctx;\n\n",
                "#[allow(unsafe_code, reason = \"gate probe\")]\n",
                "#[unsafe(no_mangle)]\n",
                "pub(crate) extern \"C\" fn bn_report_gate_probe() -> i32 {\n    0\n}\n"
            ),
        )],
        component: "bn_report_gate_probe",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove(REPORT)]),
    },
    GateSpec {
        id: "BINDING-TABLE-EXPORTS",
        owner: gates(
            "binding_table::binding_table_library_exports_outside_the_convention_are_listed",
        ),
        violation: &[Step::Write(
            "libraries/bn_distribution/src/gate_probe.rs",
            PROBE_EXPORT,
        )],
        component: "libraries/bn_distribution/src/gate_probe.rs",
        member: Member::IncludedAs("libraries/bn_gate_probe", "src/lib.rs", PROBE_EXPORT),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/binding_abi.allow",
            "# The core distribution currently has no exceptions.\n",
            "libraries/bn_gone/src/lib.rs\tgone\tscalar\n",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/binding_abi.allow")]),
    },
    GateSpec {
        id: "BNI-PERF-OBSERVER",
        owner: gates("bni_performance::bni_performance_instruction_loop_reads_no_observer"),
        violation: &[Step::Replace(
            INSTRUCTION_LOOP,
            LOOP_START,
            "for (index, instruction) in current.instructions /* self.emitter */",
        )],
        component: INSTRUCTION_LOOP,
        member: Member::FixedScope("src/lib.rs", "// self.emitter\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Replace(
            INSTRUCTION_LOOP,
            LOOP_START,
            "for (index, instruction) in current.instruction_list",
        )]),
    },
    GateSpec {
        id: "CALLEE-NAMES",
        owner: gates("callee_names::callee_names_are_not_parsed_in_call_dispatch"),
        violation: &[Step::Replace(
            "crates/bn_interp/src/executor/calls.rs",
            "\n",
            "\nlet kind = callee.strip_prefix('#');\n",
        )],
        component: "crates/bn_interp/src/executor/calls.rs",
        member: Member::FixedScope("src/lib.rs", "// strip_prefix('#')\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("crates/bn_interp/src/executor/calls.rs")]),
    },
    GateSpec {
        id: "CATALOG-KEYS",
        owner: gates("catalog_keys::every_named_text_exists_and_every_entry_is_used"),
        violation: &[Step::Write(PROBE, CATALOG_CALL)],
        component: "gate_probe_missing",
        member: Member::Scanned(
            &[Step::Write(PROBE_LIBRARY, CATALOG_CALL)],
            "gate_probe_missing",
        ),
        stale: Stale::Configuration(&[Step::Replace(
            "share/bn/catalog/cli.txt",
            "\n",
            "\ngate_probe_unused = unused\n",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("share/bn/catalog")]),
    },
    GateSpec {
        id: "CATALOG-EMBEDDED",
        owner: gates("catalog_keys::every_catalog_file_is_embedded"),
        violation: &[Step::Write(
            "share/bn/catalog/gate_probe.txt",
            "probe = text\n",
        )],
        component: "gate_probe",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("share/bn/catalog")]),
    },
    GateSpec {
        id: "CORE-LIBRARY-NAMES",
        owner: gates("core_library_names::the_core_names_no_library_that_left_it"),
        violation: &[Step::Write(PROBE, "// BNLog\n")],
        component: PROBE,
        member: Member::Included("src/lib.rs", "// BNLog\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::EmptyTree,
    },
    GateSpec {
        id: "CORE-LIBRARY-DATA",
        owner: gates("core_library_names::the_core_ships_no_data_of_a_library_that_left_it"),
        violation: &[Step::Write("share/bn/BNLog.txt", "Probe.\n")],
        component: "share/bn/BNLog.txt",
        member: Member::FixedScope("BNLog.txt", "Probe.\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("share/bn")]),
    },
    GateSpec {
        id: "DISTRIBUTION-PACKAGES",
        owner: gates("distribution::distribution_builds_only_existing_workspace_packages"),
        violation: &[Step::Replace(
            "scripts/install.sh",
            "\n",
            "\n# cargo build -p bn_gate_missing\n",
        )],
        component: "bn_gate_missing",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("scripts/install.sh")]),
    },
    GateSpec {
        id: "DISTRIBUTION-LICENSES",
        owner: gates("distribution::distribution_carries_the_license_of_every_locked_package"),
        violation: &[Step::Replace(
            "share/bn/licenses/rust-crates.txt",
            "\n* ar_archive_writer 0.5.5\n",
            "\n* gate-probe 1.0.0\n",
        )],
        component: "gate-probe 1.0.0",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("share/bn/licenses/rust-crates.txt")]),
    },
    GateSpec {
        id: "LEDGER-GATES",
        owner: gates("migration_ledger::migrated_gate_tests_and_grammar_fixtures_match_the_ledger"),
        violation: &[Step::Write(
            "tests/grammar/invalid/gate-probe.bn",
            "Probe\n",
        )],
        component: "gate-probe.bn",
        member: Member::FixedScope("src/lib.rs", "pub fn probe() {}\n"),
        stale: Stale::Configuration(&[Step::Remove(
            "tests/grammar/invalid/alternative-duplicate-member.bn",
        )]),
        unavailable: NO_LEDGER,
    },
    GateSpec {
        id: "LEDGER-CRATES",
        owner: gates("migration_ledger::crate_tests_match_the_ledger"),
        violation: &[Step::Write(
            "crates/bn_value/src/gate_probe_tests.rs",
            UNLEDGERED,
        )],
        component: "gate_probe_unledgered",
        member: Member::Scanned(
            &[Step::Write(
                "crates/bn_gate_probe/src/lib_tests.rs",
                UNLEDGERED,
            )],
            "gate_probe_unledgered",
        ),
        stale: Stale::Configuration(&[Step::Replace(
            "crates/bn_abi/src/text_tests.rs",
            "fn bounded_static_str_borrows_valid_and_rejects_invalid(",
            "fn bounded_static_str_gone(",
        )]),
        unavailable: NO_LEDGER,
    },
    GateSpec {
        id: "NO-PYTHON",
        owner: gates("no_python::the_tree_has_no_python"),
        violation: &[Step::Write("scripts/gate_probe.py", PYTHON)],
        component: "scripts/gate_probe.py",
        member: Member::Included("src/tool.py", PYTHON),
        stale: Stale::Registration,
        unavailable: Unavailable::EmptyTree,
    },
    GateSpec {
        id: "PANIC-BOUNDARY",
        owner: gates("panic_boundary::extern_c_entries_enter_the_panic_boundary"),
        violation: &[Step::Write(
            "crates/bn_interp/src/gate_probe.rs",
            "#[unsafe(no_mangle)]\npub extern \"C\" fn bn_gate_probe() -> i32 {\n    0\n}\n",
        )],
        component: "bn_gate_probe",
        member: Member::FixedScope(
            "src/lib.rs",
            "#[unsafe(no_mangle)]\npub extern \"C\" fn bn_gate_probe() -> i32 {\n    0\n}\n",
        ),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("crates/bn_copy_abi/src/lib.rs")]),
    },
    GateSpec {
        id: "PUBLIC-REFERENCES",
        owner: gates("public_references::public_files_cite_no_private_material"),
        violation: &[Step::Write("language/0.7/gate_probe.md", CITATION)],
        component: "language/0.7/gate_probe.md",
        member: Member::Included("README.md", CITATION),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/public_references.allow",
            "language/0.7/0.7.md\tHMAC-SHA-256\t",
            "language/0.7/gone.md\tGONE-1\tgone\nlanguage/0.7/0.7.md\tHMAC-SHA-256\t",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/check-public-references.sh")]),
    },
    GateSpec {
        id: "SHARED-LOGIC",
        owner: gates("shared_logic::no_code_is_written_twice_across_crates"),
        violation: &[
            Step::Write(PROBE, DUPLICATED),
            Step::Write("crates/bn_limits/src/gate_probe.rs", DUPLICATED),
        ],
        component: "gate probe literal written in two crates",
        member: Member::Named("crates/bn_lib_gate_probe"),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/shared_logic.allow",
            "window\tcrates/bn_ir/src/model.rs|crates/bn_runtime_instrumentation/src/events.rs (2)\t",
            "literal\tgate probe stale literal of no crate\tgone\nwindow\tcrates/bn_ir/src/model.rs|crates/bn_runtime_instrumentation/src/events.rs (2)\t",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/shared_logic.allow")]),
    },
    GateSpec {
        id: "SOURCE-SIZE",
        owner: gates("source_size::source_files_stay_within_their_line_budget"),
        violation: &[Step::Lines(PROBE, "// line", 1001)],
        component: PROBE,
        member: Member::Scanned(
            &[Step::Lines(PROBE_LIBRARY, "// line", 1001)],
            "crates/bn_gate_probe",
        ),
        stale: Stale::Configuration(&[Step::Remove("crates/bn_ir/src/validate.rs")]),
        unavailable: Unavailable::EmptyTree,
    },
    GateSpec {
        id: "FILE-NAMES",
        owner: gates("source_size::no_helpers_filenames"),
        violation: &[Step::Write(PROBE_HELPERS, "// line\n")],
        component: PROBE_HELPERS,
        member: Member::Included("src/probe_utils.rs", "// line\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::EmptyTree,
    },
    GateSpec {
        id: "SPEC-DECISIONS",
        owner: gates("spec_decisions::every_decision_the_specification_cites_is_in_its_change_log"),
        violation: &[Step::Replace(
            HOST_NET,
            "\n",
            "\nA probe rule (BDFL decision, 2099-01-01).\n",
        )],
        component: "2099-01-01",
        member: Member::FixedScope("README.md", "A rule (BDFL decision, 2099-01-01).\n"),
        stale: Stale::Registration,
        unavailable: NO_SPEC,
    },
    GateSpec {
        id: "GRAMMAR-UNAMBIGUOUS",
        owner: gates(
            "grammar_unambiguous::every_valid_fixture_derives_uniquely_under_the_normative_grammar",
        ),
        violation: &[Step::Replace(
            "language/0.7/0.7.ebnf",
            "new-expression       = \"NEW\" region-element-type \"[\" expression \"]\"",
            "new-expression       = \"NEW\" region-element-type [ \"[\" expression \"]\" ]",
        )],
        component: "language/0.7/0.7.ebnf",
        member: Member::FixedScope("README.md", "NEW INTEGER[2]\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("language/0.7/0.7.ebnf")]),
    },
    GateSpec {
        id: "LANGUAGE-AUTONOMY",
        owner: gates("language_autonomy::no_version_of_the_language_cites_the_files_of_another"),
        violation: &[Step::Replace(
            HOST_NET,
            "\n",
            "\nThe rule is that of `language/0.1/0.1.md`.\n",
        )],
        component: HOST_NET,
        member: Member::FixedScope("README.md", "See `language/0.1/0.1.md`.\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove("language")]),
    },
    GateSpec {
        id: "SUPPRESSIONS",
        owner: gates("suppressions::every_suppression_is_listed_with_its_reason"),
        violation: &[Step::Write(PROBE, "#[allow(dead_code)]\nfn probe() {}\n")],
        component: PROBE,
        member: Member::Included("src/lib.rs", "#[allow(dead_code)]\nfn probe() {}\n"),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/suppressions.list",
            "crates/bn_rt/src/secure_fs.rs\tdead_code\t",
            "crates/bn_value/src/gone.rs\tdead_code\tgone\ncrates/bn_rt/src/secure_fs.rs\tdead_code\t",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/suppressions.list")]),
    },
    GateSpec {
        id: "TEST-LAYOUT",
        owner: gates("test_layout::unit_tests_live_in_named_files_beside_their_modules"),
        violation: &[Step::Write(PROBE, "#[test]\nfn probe() {}\n")],
        component: PROBE,
        member: Member::Included("src/lib.rs", "#[test]\nfn probe() {}\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::EmptyTree,
    },
    GateSpec {
        id: "TEST-PREREQS",
        owner: gates("test_prereqs::test_prerequisites_are_built_by_one_script"),
        violation: &[Step::Write("scripts/gate-probe.sh", "cargo build -p bni\n")],
        component: "scripts/gate-probe.sh",
        member: Member::FixedScope("build.sh", "cargo build -p bni\n"),
        stale: Stale::Registration,
        unavailable: Unavailable::Steps(&[Step::Remove(".github")]),
    },
    GateSpec {
        id: "TEXT-LITERALS",
        owner: gates("text_literals::production_code_has_no_new_text_literal"),
        violation: &[Step::Write(
            PROBE,
            "pub const PROBE: &str = \"a gate probe literal\";\n",
        )],
        component: PROBE,
        member: Member::Included(
            "src/lib.rs",
            "pub const PROBE: &str = \"a gate probe literal\";\n",
        ),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/text_literals.list",
            "crates/bn_capability/src/lib.rs\tidentifier\tHOST.Clock\n",
            "crates/bn_capability/src/lib.rs\tidentifier\tHOST.Clock\ncrates/bn_value/src/gone.rs\tidentifier\tGONE\n",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/text_literals.list")]),
    },
    GateSpec {
        id: "UNSAFE-LOCATIONS",
        owner: gates("unsafe_locations::unsafe_code_lives_only_in_approved_files"),
        violation: &[Step::Write(PROBE, "#![allow(unsafe_code)]\n")],
        component: PROBE,
        member: Member::Included("src/lib.rs", "#![allow(unsafe_code)]\n"),
        stale: Stale::Configuration(&[Step::Replace(
            "tests/unsafe_locations.list",
            "crates/bn_abi/src/report.rs\t",
            "crates/bn_value/src/gone.rs\tgone\ncrates/bn_abi/src/report.rs\t",
        )]),
        unavailable: Unavailable::Steps(&[Step::Remove("tests/unsafe_locations.list")]),
    },
];

/// Rules of the documentation targets.
const DOCUMENT_RULES: &[GateSpec] = &[
    document_rule(
        "DOC-ISOLATION",
        "real_core_contracts_resolve_without_siblings",
        "doc_isolation",
        &[Step::Replace(
            HOST_NET,
            "\n",
            "\nSee [the probe](gate-probe-missing.md).\n",
        )],
        "gate-probe-missing.md",
        Unavailable::Steps(&[Step::Remove("language/0.7/README.md")]),
    ),
    document_rule(
        "DOC-WEB-ADMISSION",
        "active_core_text_leaves_web_admission_policy_to_the_module",
        "doc_library_ownership",
        &[Step::Replace(HOST_NET, "\n", "\nEgressPolicy\n")],
        HOST_NET,
        NO_HOST_NET,
    ),
    document_rule(
        "DOC-BNDATA-SIGNATURES",
        "core_text_does_not_define_bndata_column_copy_signatures",
        "doc_library_ownership",
        &[Step::Replace(
            SPEC,
            "\n",
            "\nRegions that `BNData` hands to the caller\n",
        )],
        SPEC,
        NO_SPEC,
    ),
    document_rule(
        "DOC-MODULE-DISTRIBUTION",
        "core_module_instructions_describe_separate_distribution",
        "doc_modules",
        &[Step::Replace(MODULES, "\n", "\nstill shipped by this\n")],
        MODULES,
        NO_MODULES,
    ),
    document_rule(
        "DOC-MODULE-DISCOVERY",
        "current_spec_leaves_module_discovery_to_its_dedicated_section",
        "doc_modules",
        &[Step::Replace(
            SPEC,
            "\n",
            "\nworking directory is not a standard-module overlay\n",
        )],
        SPEC,
        NO_SPEC,
    ),
    document_rule(
        "DOC-OWNERSHIP",
        "current_core_documentation_respects_its_ownership_boundary",
        "doc_ownership",
        &[Step::Replace(
            HOST_NET,
            "\n",
            "\nSee bnstd/language/0.7/web.md.\n",
        )],
        HOST_NET,
        Unavailable::Steps(&[Step::Remove("language/0.7")]),
    ),
];

/// The groups, in the order the cases run them.
const GROUPS: [&[GateSpec]; 3] = [COMMAND_AND_SHELL, TREE_RULES, DOCUMENT_RULES];

/// The rows `gate_arch` specifies.
fn is_architecture_row(id: &str) -> bool {
    (id.starts_with("DEPS-") || id.starts_with("SHARED-CORES-"))
        && !matches!(id, "DEPS-ADVISORIES" | "DEPS-LICENSES")
}

fn specs() -> Vec<GateSpec> {
    GROUPS
        .iter()
        .flat_map(|group| group.iter().copied())
        .collect()
}

#[test]
fn every_rule_row_has_one_specification() {
    let specs = specs();
    let mut problems = Vec::new();
    for row in GATE_INVENTORY
        .iter()
        .filter(|row| !matches!(row.site, RuleSite::Harness) && !is_architecture_row(row.id))
    {
        let count = specs.iter().filter(|spec| spec.id == row.id).count();
        if count != 1 {
            problems.push(format!("{}: {count} specifications", row.id));
        }
    }
    for spec in &specs {
        if !GATE_INVENTORY.iter().any(|row| row.id == spec.id) {
            problems.push(format!("{}: not an inventory row", spec.id));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn policy_c1_the_tracked_tree_is_clean() {
    gate_bench::c1_the_tracked_tree_is_clean(&specs());
}

#[test]
fn policy_c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component() {
    gate_bench::c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component(
        &specs(),
    );
}

#[test]
fn policy_c4_a_new_member_is_scanned_or_explicitly_out_of_scope() {
    gate_bench::c4_a_new_member_is_scanned_or_explicitly_out_of_scope(&specs());
}

#[test]
fn policy_c5_a_stale_exception_configuration_or_registration_is_detected() {
    gate_bench::c5_a_stale_exception_configuration_or_registration_is_detected(&specs());
}

#[test]
fn policy_c6_an_unavailable_input_is_a_checker_failure() {
    gate_bench::c6_an_unavailable_input_is_a_checker_failure(&specs());
}
