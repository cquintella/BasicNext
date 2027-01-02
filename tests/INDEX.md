# Test index

The integration suite of package `bn` lives in this directory, apart from
the crates. One row is one module wired into a Cargo target. A test function
keeps its name in the source; filter it as `<target>::<module>::<function>`.

This index says whether a module is wired into a default run. It does not
yet say whether that module still matches the architecture. Nothing here is
marked retired for that reason.

Crate-local tests stay beside their crate. `migration-ledger.csv` is their
migration record, not this index.

## Status and when

| Status | Meaning |
| --- | --- |
| wired | Compiled into the target and run by `cargo test --locked -p bn --test <target>`. |
| ignored | Present, excluded from the default run. The reason is on the `#[ignore]`. |
| helper | Code the harness compiles or spawns. Not a case. |
| fixture | Source or data a harness reads. Not a case by itself. |

| When | Command, from `basicnext/` |
| --- | --- |
| activity | `cargo test --locked -p bn --test <target> <module>` after `scripts/build-test-prereqs.sh` when the test runs `bni` or `bnc`. |
| sprint gate | `bash scripts/test-battery.sh --gates` (format, clippy, `scripts/repository-gates.sh`, then `gates`, `codegen`, `frontend`, the four `doc_*` targets, and two filters of `programs`). |
| bucket close | `bash scripts/test-battery.sh` (every test binary of the workspace). |
| release | `bash scripts/test.sh --release --test gates -- --ignored bni_performance`. |
| manual | Named in the row. Not part of either battery. |

## Targets

### `gates` — repository gates

Type: gate. When: sprint gate and bucket close. Status: wired, except the
two modules below.

| Module | File | What it holds |
| --- | --- | --- |
| `abi_exports` | `gates/abi_exports.rs` | Every runtime export is reached or listed. List: `abi_exports.list`. |
| `binding_table` | `gates/binding_table.rs` | Binding table against the module. |
| `binding_table_descriptor` | `gates/binding_table_descriptor.rs` | Descriptor file against exports and signatures. |
| `callee_names` | `gates/callee_names.rs` | Callee names in the IR. |
| `catalog_keys` | `gates/catalog_keys.rs` | Catalog keys. |
| `core_library_names` | `gates/core_library_names.rs` | The core does not name a library. |
| `crypto_surface` | `gates/crypto_surface.rs` | Crypto surface stays inside its library. |
| `dependency_gate` | `gates/dependency_gate.rs` | Crate edges. |
| `migration_ledger` | `gates/migration_ledger.rs` | The ledger matches the suite. |
| `no_python` | `gates/no_python.rs` | No Python in the tree. |
| `pre_commit` | `gates/pre_commit.rs` | The pre-commit hook. |
| `public_references` | `gates/public_references.rs` | No private path in a public file. Drives `check-public-references.sh`. |
| `shared_cores` | `gates/shared_cores.rs` | Shared cores. Drives `check-shared-cores.sh`. |
| `shared_logic` | `gates/shared_logic.rs` | No lock-unwrap in production. |
| `source_size` | `gates/source_size.rs` | Source-size ratchet; no file named `helpers`, `utils`, `misc` or `common`. |
| `suppressions` | `gates/suppressions.rs` | The suppression list. |
| `test_prereqs` | `gates/test_prereqs.rs` | Test prerequisites. |
| `text_literals` | `gates/text_literals.rs` | User-visible text is catalogued. |
| `web_failures` | `gates/web_failures.rs` | Web failure surface. |
| `web_surface` | `gates/web_surface.rs` | Web surface stays inside its library. |

| Module | File | Status | When |
| --- | --- | --- | --- |
| `bni_performance` | `gates/bni_performance.rs` | ignored | release. Four wall-clock measurements. Fixtures in `bench/`. |
| `test_support` | `gates/test_support.rs` | mixed | The selector test is wired. Five `support_*_child` functions are ignored and spawned by that selector. |

Shell gates called by `scripts/repository-gates.sh`, so they run at the
sprint gate: `check-advisories.sh`, `check-forbidden-deps.sh`,
`check-licenses.sh`, `check-shared-cores.sh`, `check-value-layout.sh`.
`check-forbidden-deps.sh` also runs from `scripts/pre-commit`.
`windows-console-evidence.ps1` is manual, on the Windows host. Each shell
rule rejects through `gate_reject <RULE-ID>` from `gate-rule.sh`, so its
output names the rule.

### `gate_index` — gate inventory

Type: integration, in process. When: bucket close and CI. Status: wired.
`support/gate_inventory.rs` registers one row per mandatory rule (shell
`gate_reject` sites, pre-tag commands, and the real-tree tests of `gates`
and the documentation targets), with every other test of those targets as a
case of one row. `gate_index.rs` discovers the rules independently and
fails with the rule ID of any unregistered, missing or duplicated one.

### `gate_cases` — gate evidence

Type: integration, in process. When: bucket close and CI. Status: wired.
Each inventory row binds its cases C1–C6 to `#[test]` functions
(`support/gate_evidence.rs` validates them). A binding that matches zero
tests, a case mapped twice, or a rule-test binding on a row without one
fails. Missing cases are listed by the ignored `report_missing_cases`.

### `gate_arch` — dependency and placement rules

Type: integration, spawns the real checkers and `cargo tree`. When: bucket
close and CI. Status: wired. One specification per dependency or placement
rule (`DEPS-*`, `SHARED-CORES-*`); six table-driven tests run C1–C6 for
every row on isolated copies of the tracked sources.
The cases run on `support/gate_bench.rs`, the engine `gate_policy` shares.
`support/dependency_rules.rs` holds the `bnc` and `bn_rt` dependency rules
shared with `gates/dependency_gate.rs`.

### `gate_policy` — every other core rule

Type: integration, spawns the real checkers, cargo (fmt, clippy, deny) and
the pre-commit hook, and re-runs each Rust rule test on a changed copy.
When: bucket close and CI. Status: wired. One specification per rule not
covered by `gate_arch`: the battery commands, the hook, the value layout and
cargo-deny scripts, the rule tests of `gates` and the four `doc_*` targets.
A Rust rule reads the tree named by `BN_GATE_TREE` (`support::gate_root`)
and prefixes its verdict with `gate rule <ID>: `, so a rejection is told
apart from a checker failure. Six table-driven tests run C1–C6 for every row.

### `gate_baselines` — integrity of the exception lists

Type: integration, runs each list's production rule on an isolated copy.
When: bucket close and CI. Status: wired. Every exception list (`*.allow`,
`*.allowlist`, `*.list` under `tests/` and `scripts/`) has one row, or is
named as no gate's list. With a seeded violation, its exact entry passes;
the entry listed twice, an entry for nothing, a wider entry, and an entry
without its reason are rejected; and a new violation beside the accepted one
is still rejected.

### `public_reference_files` — private identifiers in every text file

Type: integration, runs `check-public-references.sh`. When: bucket close and
CI. Status: wired. An issue number, a process decision or an activity planted in
a CSV, a JSON and a plain comment is found; public names of a similar shape
pass; the tree holds none.

### `gate_impact` — changed-package selection

Type: integration, runs `scripts/check-change.sh --list-packages` on a
committed copy of the tracked tree. When: bucket close and CI. Status: wired.
A change to one crate selects its transitive workspace dependents (a member
added later included) and the root package; a dependency graph that cannot be
read fails the run instead of selecting nothing.

### `temporary_files` — tests leave nothing behind

Type: integration, runs `scripts/check-change.sh` on a small package of its own.
When: bucket close and CI. Status: wired. The script runs the tests with an
empty temporary folder of their own; a passing test that leaves a file there
fails the check, and one that removes its file passes.

### `task_output_load` — the output of a finished task

Type: parity. When: bucket close and CI. Status: wired. 200 runs on each
backend, 12 at once, of a program that ends without an `AWAIT`: what its
finished task wrote is always there. `support/finished_tasks.rs` holds the BN
source that proves, without a clock, that a task has finished; `eprint` uses it
too.

### `keyboard_harness` — the terminal of the keyboard tests

Type: integration, Unix only. When: bucket close and CI. Status: wired. Eight
threads open 1600 terminals and run 200 children: each test keeps its own
terminal. `support/pty.rs` is the only place that opens one.

### `library_call_targets` — library function values and direct call targets

Type: conformance and native IR. When: bucket close and CI. Status: wired.
Direct calls add no comparison to an indirect call's diagnostic lookup.
A library function returned as a value still reports the program's call site.

### `library_stop_place` — origins of diagnostics in library destructors and tasks

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
Library destructors report the release site, and tasks retain the program call
that launched them.

### `library_stop_control` — library stop reports with control characters

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
A control character in a source comment preserves the stop report and its caret.

### `library_callbacks` — the place of a stop between a program and a library

Type: parity, in the three modes. When: bucket close and CI. Status: wired. A
library written in BN only calls the program back: a stop in program code is
reported in the callback, and one in a library body at the innermost call of the
program, by name or through a FUNCTION value.

### `alternative_equality` — `=` of alternative types

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
Two values are equal when they hold the same member with equal values: every
kind of member, a value of a member, a narrower alternative, `Error`, the
fields of a `STRUCT`, and a numeric literal, which is the member it takes.

This target also checks alternative function results, optional function
bindings, and equality of function values held in an alternative.

### `alternative_vector_storage` — copies of fixed vectors in alternative types

Type: conformance, in the three modes, and native leak detection on Unix.
When: bucket close and CI. Status: wired. Assignments and returns keep a
separate vector in each binding, instance field, and STATIC field.

### `alternative_struct_storage` — copies of STRUCTs in alternative types

Type: conformance, in the three modes, and native leak detection on Unix.
When: bucket close and CI. Status: wired. Assignments, fields, parameters,
and function results copy the STRUCT and keep its references alive.

### `embedded_descriptor`
 — a linked provider and its descriptor

Type: conformance, `bni`. When: bucket close and CI. Status: wired.
A provider linked into `bni` is refused before `Start` when the module the
program imports has another interface; comments do not change the interface.

### `function_type_alternatives` — an alternative type inside a `FUNCTION` type

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
A `FUNCTION` type whose parameter is an alternative type is the type of a local,
of a parameter and of a result, also inside another `FUNCTION` type.

### `literal_arguments` — a literal argument has the type of the parameter

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
A numeric literal given to a function, a method, a `CONSTRUCTOR`, a `FUNCTION`
value, an `INTERFACE` call or a task is the member it takes of an alternative
type, and has the width and the precision of the parameter.

### `method_function_parameter` — a method takes a `FUNCTION`

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
A `STATIC` method, an instance method and a `CONSTRUCTOR` take a parameter of
a `FUNCTION` type, as a function does; a comma without a parameter is refused.

### `narrowed_parameters` — a parameter keeps its declared type

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
A parameter of an alternative type whose first use is a narrowed one, on the
right of an `AND`, keeps its value in functions and methods; one a method does not
read leaves the others in place when the call goes through an `INTERFACE` or a
base class.

### `parameter_parentheses` — the delimiters of a parameter list

Type: conformance. When: bucket close and CI. Status: wired.
A list opens with `(` and closes with `)`, in every place that declares
parameters; a type with brackets or parentheses of its own is accepted.

### `native_or_na` — the only `OR NA` result of a native member

Type: conformance, in the three modes. When: bucket close and CI. Status: wired.
`FLOAT OR NA` is accepted; any other `T OR NA`, in the module or in its
descriptor, is `BINDING_INVALID` before the program runs.

### `large_vectors` — the length of a fixed vector and `bnc`

Type: parity, and the emitted LLVM text. When: bucket close and CI. Status:
wired. A large vector, local or `STATIC`, compiles at once, with a text that
does not grow with its length, and prints what `bni` prints.

### `print_failure` — a program that cannot print

Type: parity, in the three modes, Unix only. When: bucket close and CI. Status:
wired. A stream closed before the start, a reader that left and a full output
end the program with an error; the null device, and a program that prints
nothing, do not.

### `struct_matrix` — a field with a vector of two or more dimensions

Type: parity. When: bucket close and CI. Status: wired. Stores through its
indices, copies, replacements and the end of its objects, in a `STRUCT`, an
object and a `STATIC`.

### `struct_return` — the objects of a returned `STRUCT`

Type: parity. When: bucket close and CI. Status: wired. The objects of a
vector field end once when a function returns the `STRUCT` to a binding, an
assignment, an argument, a loop or nowhere.

### `struct_elements` — vectors of `STRUCT`s

Type: parity. When: bucket close and CI. Status: wired. Each element of a
vector of one or more dimensions is a value of its own: made by its own
default, copied when the vector is stored, passed or returned, and ended once.

### `diagnostic_codes` — every registered code is used

Type: source gate. When: bucket close and CI. Status: wired. Each code of the
registry of `bn_diag` has a place of the toolchain that emits it and a test that
names it.

### `installer_bnstd` — the installer and the standard libraries

Type: end-to-end test. When: a change of an installer, bucket close and CI.
Status: wired. The installer of the system under test installs a package of a
small library that fits, and refuses one that is changed, incomplete, for another
version or with a file out of place; the uninstall leaves no file.

### `submatrix_store` — a matrix stored into a bigger one

Type: parity. When: bucket close and CI. Status: wired. A store of a whole
matrix into an element of a vector of three or more dimensions copies its
elements, in a binding, a field, an object and a `STATIC`, and ends the objects
it replaces.

### `gate_members` — the frontend boundary in every member

Type: integration, spawns the real checkers and `cargo tree`. When: bucket
close and CI. Status: wired. Names the frontend in every workspace member and
expects a refusal in each one outside the seven that work on source; then gives
`bn_rt`, `bn_interp`, `bn_llvm` and `bn_distribution` a dependency that reaches
the frontend through another crate, one at a time.

### `gate_mutations` — mutation tests of the gate checkers

Type: integration, mutates the checker copies of an isolated tree. When:
bucket close and CI. Status: wired. Each mutant inverts a condition, omits a
rejection, skips a scanned directory or always passes, in
`scripts/check-forbidden-deps.sh` or `tests/check-shared-cores.sh`; every
checker carries all four kinds. After a green control run of the intended
C1–C6 case, the mutant must parse (`bash -n`) and fail that case with the
predicted outcome. Equivalent mutants are listed apart, with the reason,
and must leave their case green.

### `gate_repeatability` — repeatable gate verdicts

Type: integration, runs production checkers on isolated copies. When:
bucket close and CI. Status: wired. The same seeded violations give the same
rule IDs, components and verdicts when written in another order, when two
fresh copies are checked serially or in parallel, and with a cold or a warm
cargo target directory. No message names the tree it came from; a checker
mutant that does is detected, which proves the comparison.

### `gate_runner` — isolated gate harness

Type: integration, spawns the real checker. When: bucket close and CI.
Status: wired. `support/gate_runner.rs` copies tracked sources into a
temporary tree, applies one reversible change, runs a production checker
and classifies the run as clean, rejected (rule lines with exit 1) or a
checker failure (anything else). The test proves the checkout is unchanged
and the tree is removed.

### Core documentation gates

These standalone targets run in the sprint gate and at bucket close.

| Target | What it checks |
| --- | --- |
| `doc_isolation` | Required local targets resolve without sibling repositories. |
| `doc_library_ownership` | Active core rules exclude library-owned admission policies and column-copy signatures. |
| `doc_modules` | Core module installation and discovery instructions. |
| `doc_ownership` | Active contract ownership, public paths, and missing-input detection. |

### `frontend` — shared frontend

Type: unit and integration, in process. When: sprint gate and bucket close.
Status: wired.

| Module | File | What it holds |
| --- | --- | --- |
| `lexer` | `frontend/lexer.rs` | Tokens. |
| `parser` | `frontend/parser.rs` | Grammar. |
| `precedence` | `frontend/precedence.rs` | Expression precedence. |
| `semantic` | `frontend/semantic.rs` | Names, types, diagnostics. |
| `module_graph` | `frontend/module_graph.rs` | Imports and the module graph. |
| `ir` | `frontend/ir.rs` | Lowering. |
| `ir_names` | `frontend/ir_names.rs` | Names in the lowered IR. |
| `validated_ir` | `frontend/validated_ir.rs` | IR validation. |
| `compound_assignment` | `frontend/compound_assignment.rs` | Compound assignment. |
| `inexact_integer_literal` | `frontend/inexact_integer_literal.rs` | Inexact integer literals. |
| `numeric_literal_range` | `frontend/numeric_literal_range.rs` | Literal range. |
| `loop_scope` | `frontend/loop_scope.rs` | Loop scope. |
| `narrowing_scope` | `frontend/narrowing_scope.rs` | Narrowing scope. |
| `unused_struct_field` | `frontend/unused_struct_field.rs` | Unused struct fields. |
| `u1` | `frontend/u1.rs` | `U1`. |
| `host_fs_directories` | `frontend/host_fs_directories.rs` | Directory operations at the frontend. |

### `codegen` — native lowering

Type: integration. When: sprint gate and bucket close. Status: wired.

| Module | File | What it holds |
| --- | --- | --- |
| `codegen_tests` | `codegen/codegen_tests.rs` | Lowering to LLVM text. Gold files in `gold/`. |
| `compiler_capabilities` | `codegen/compiler_capabilities.rs` | What the native toolchain accepts. Data: `compiler-capabilities.json`. |

### `execute` — interpreter in process

Type: integration. When: bucket close; during an activity, the one module.
Status: wired. `execute/support.rs` is a helper.

| Module | File | What it holds |
| --- | --- | --- |
| `language` | `execute/language.rs` | Language behaviour through `HostEnv`. |
| `values` | `execute/values.rs` | Values. |
| `strings` | `execute/strings.rs` | Strings. |
| `host_env` | `execute/host_env.rs` | `HOST.Env`. |
| `host_exec` | `execute/host_exec.rs` | `HOST.Exec`. |
| `host_fs` | `execute/host_fs.rs` | `HOST.FileSystem`. |
| `host_net` | `execute/host_net.rs` | `HOST.Net`. |
| `host_dispatch` | `execute/host_dispatch.rs` | `BNDispatch`. |
| `bn_log` | `execute/bn_log.rs` | `BNLog`. |
| `bn_math` | `execute/bn_math.rs` | `BNMath`. |
| `bn_json` | `execute/bn_json.rs` | `BNJson`. |
| `bn_data` | `execute/bn_data.rs` | `BNData`. |
| `bn_sqlite` | `execute/bn_sqlite.rs` | `BNSqlite`. |
| `bn_web` | `execute/bn_web.rs` | `BNWeb`. |

### `programs` — both backends

Type: parity, and two snapshot modules. When: bucket close. The sprint gate
runs only `cli_snapshots` and `help_and_man_page_document_the_same_options`.
Status: wired.

| Module | File | Type | What it holds |
| --- | --- | --- | --- |
| `parity` | `programs/parity.rs` | parity | The cross-backend matrix. Reads `grammar/`, `host/` and `conformance/`. |
| `parity_regressions` | `programs/parity_regressions.rs` | parity | Regressions that stay as programs. |
| `compiler_parity` | `programs/compiler_parity.rs` | parity | Compiler-side parity. |
| `conformance` | `programs/conformance.rs` | conformance | `conformance/<scope>/*.bn` against its `.expected`. |
| `cli_snapshots` | `programs/cli_snapshots.rs` | snapshot | CLI text. Expected text in `snapshots/`. Sprint gate. |
| `binding_carried` | `programs/binding_carried.rs` | parity | A binding carried across a call. |
| `compound_assignment` | `programs/compound_assignment.rs` | parity | Compound assignment. |
| `destructuring` | `programs/destructuring.rs` | parity | Destructuring. |
| `narrowing` | `programs/narrowing.rs` | parity | Narrowing conversions. |
| `signed_zero` | `programs/signed_zero.rs` | parity | Signed zero. |
| `loop_scope` | `programs/loop_scope.rs` | parity | Loop scope. |
| `out_slot_loop` | `programs/out_slot_loop.rs` | parity | Out-slot in a loop. |
| `struct_vector_literals` | `programs/struct_vector_literals.rs` | parity | Struct and vector literals. |
| `math_expressions` | `programs/math_expressions.rs` | parity | Math expressions. |
| `bnmath_angles` | `programs/bnmath_angles.rs` | parity | `BNMath` angles. |
| `spec_0_6_5_s13` | `programs/spec_0_6_5_s13.rs` | parity | The 0.6.5 S13 cases. |
| `runtime_locks` | `programs/runtime_locks.rs` | parity | Runtime locks. |
| `library_handle_release` | `programs/library_handle_release.rs` | parity | Library handle release. |
| `host_handle_release` | `programs/host_handle_release.rs` | parity | Host handle release. |
| `crypto_handle_release` | `programs/crypto_handle_release.rs` | parity | Crypto handle release. |
| `crypto_limits` | `programs/crypto_limits.rs` | parity | Crypto limits. |
| `crypto_tour` | `programs/crypto_tour.rs` | parity | Crypto tour. |
| `compress_module` | `programs/compress_module.rs` | parity | `BNCompress`. |
| `compress_policy` | `programs/compress_policy.rs` | parity | Compress policy. |
| `fs_directories_policy` | `programs/fs_directories_policy.rs` | parity | Directory policy. |
| `exec_sandbox` | `programs/exec_sandbox.rs` | parity | `HOST.Exec` where the system withholds the descriptors of a process. |
| `exec_signal_child` | `programs/exec_signal_child.rs` | parity | A child that raises a signal. |
| `closed_pipe` | `programs/closed_pipe.rs` | parity | A pipe whose reader leaves: the write is an `Error`. |
| `net_quota` | `programs/net_quota.rs` | parity | Net quota. |
| `https_trust_roots` | `programs/https_trust_roots.rs` | parity | HTTPS trust roots. |
| `web_client_tour` | `programs/web_client_tour.rs` | parity | Web client tour. |
| `web_server_members` | `programs/web_server_members.rs` | parity | Web server members. |
| `web_server_options` | `programs/web_server_options.rs` | parity | Web server options. |
| `web_static_policy` | `programs/web_static_policy.rs` | parity | Static web policy. |
| `web_string_results` | `programs/web_string_results.rs` | parity | Web string results. |
| `web_error_fields` | `programs/web_error_fields.rs` | parity | Web error fields. |
| `web_cookie_set_errors` | `programs/web_cookie_set_errors.rs` | parity | Cookie errors. |
| `web_default_cookie_policy` | `programs/web_default_cookie_policy.rs` | parity | Default cookie policy. |
| `web_duplicate_header` | `programs/web_duplicate_header.rs` | parity | Duplicate header. |
| `web_egress_policy_bounds` | `programs/web_egress_policy_bounds.rs` | parity | Egress bounds. |
| `web_narrowed_handles` | `programs/web_narrowed_handles.rs` | parity | Narrowed web handles. |
| `web_refused_connection` | `programs/web_refused_connection.rs` | parity | Refused connection. |
| `web_crypto_bytes` | `programs/web_crypto_bytes.rs` | parity | Shared crypto bytes. |

### `host` — HOST programs

Type: conformance. When: bucket close. Status: wired. The `.bn` files in
`host/` are fixtures; `host_conformance` runs them.

| Module | File | What it holds |
| --- | --- | --- |
| `host_conformance` | `host/host_conformance.rs` | Every `host/*.bn` program. |

### `values` — value model

Type: integration. When: bucket close. Status: wired.

| Module | File | What it holds |
| --- | --- | --- |
| `value_matrix` | `values/value_matrix.rs` | Value cases. |
| `alternatives_matrix` | `values/alternatives_matrix.rs` | Alternatives. |
| `ownership_matrix` | `values/ownership_matrix.rs` | Ownership. |
| `arc_differential` | `values/arc_differential.rs` | ARC counts. |
| `string_region` | `values/string_region.rs` | Regions of `STRING`: defaults, writes, aliases, owners, stops and refusals. |
| `vector_large_fixed` | `values/vector_large_fixed.rs` | Large fixed vectors: the program stack, its configuration, and `STACK_OVERFLOW` wherever a frame does not fit. |
| `vector_field_leak` | `values/vector_field_leak.rs` | The end of an object, and a replaced field, end the vectors and the `STRUCT`s they hold once. |
| `vector_field_return` | `values/vector_field_return.rs` | Returned and passed values that hold a vector of an object that ends or changes. |
| `vector_matrix` | `values/vector_matrix.rs` | Vector operations, elements, places and dimensions. |
| `vector_differential` | `values/vector_differential.rs` | Seeded vector programs against a model. |
| `heap` | `values/heap.rs` | Heap behaviour. |

### `ffi` — `BNFfi`

Type: parity. When: sprint gate and bucket close. Status: wired. The target
is `ffi.rs` itself; `ffi/*.c` and `ffi/*.bn` are fixtures.

### `instrumentation` — runtime events

Type: integration. When: bucket close. Status: wired. The target is
`instrumentation.rs` itself.

## Fixture directories

Read by a harness above. Status: fixture. Not run on their own.

| Directory | Read by | What it holds |
| --- | --- | --- |
| `grammar/valid/`, `grammar/invalid/` | `frontend`, `programs::parity` | One construct per file. The table of required results is `grammar/README.md`. |
| `conformance/` | `programs::conformance` | A program and its `.expected` output. |
| `modules/` | `frontend::module_graph`, `programs` | Multi-file programs. |
| `native-nul/` | `programs::compiler_parity` | A NUL inside a length-delimited string. |
| `runtime-traps/` | `programs::compiler_parity`, `programs::parity_regressions` | Inputs that must become a diagnostic, not a panic. |
| `bench/` | `gates::bni_performance` | Programs for the release measurement. |
| `gold/` | `codegen` | LLVM text. |
| `snapshots/` | `programs::cli_snapshots` | CLI text. |
| `fixtures/` | host, crypto and web programs | CSV, JSON vectors, TLS material, the `HOST.Exec` helper. |

## Helpers

| File | Status | Used by |
| --- | --- | --- |
| `support/` | helper | Every target that links it. |
| `execute/support.rs` | helper | `execute`. |
| `fixtures/host_exec_helper.rs` | helper | Compiled with `rustc` and run as a real child. |
| `*.allow`, `*.list`, `suppressions.list` | fixture | The gate of the same name. |
| `migration-ledger.csv` | fixture | `gates::migration_ledger` and each target's ledger check. |
