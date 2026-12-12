//! The gate inventory matches the rules the repository actually runs.
//!
//! Discovery reads the gate entry points independently of the inventory:
//! the pre-tag block of `scripts/test-battery.sh`, the runner list of
//! `scripts/repository-gates.sh`, the modules of `tests/gates.rs`, every
//! shell script those reach by path, and the `#[test]` functions of the
//! gate targets. Both directions are compared; each finding names one rule ID.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::string_slice,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

mod support;

#[path = "support/gate_inventory.rs"]
mod gate_inventory;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use gate_inventory::{EXCLUDED_INVOCATIONS, ExcludedInvocation, GATE_INVENTORY, GateRow, RuleSite};
use support::{TestDir, workspace_root};

const BATTERY: &str = "scripts/test-battery.sh";
const RUNNER: &str = "scripts/repository-gates.sh";
const GATES_REGISTRY: &str = "tests/gates.rs";
const GATES_BLOCK_START: &str = "if [[ $GATES_ONLY == 1 ]]; then";
const GATES_BLOCK_END: &str = "\nfi\n";
const RUNNER_LIST_START: &str = "REPOSITORY_GATES=(";
const REJECT: &str = "gate_reject";
const PATH_ATTRIBUTE: &str = "#[path = \"";
const SHELL_ROOTS: [&str; 2] = ["tests/", "scripts/"];
const HOOK_SCRIPT: &str = "scripts/pre-commit";
const SHELL_EXTENSION: &str = "sh";
const ROOT_PREFIXES: [&str; 2] = ["$repo_root/", "${repo_root}/"];

/// What discovery found in one tree.
#[derive(Debug, Default)]
struct Discovery {
    /// Shell rule ID → scripts that reject with it.
    shell_rules: BTreeMap<String, BTreeSet<String>>,
    /// Rust file → its `#[test]` functions.
    rust_tests: BTreeMap<String, Vec<String>>,
    /// Command lines of the pre-tag block.
    commands: BTreeSet<String>,
    /// `--test` targets of the pre-tag block.
    targets: BTreeSet<String>,
    /// Every file read, relative to the root.
    inputs: BTreeSet<String>,
}

/// Reads the gate entry points of one tree.
struct GateDiscovery<'root> {
    root: &'root Path,
    found: Discovery,
}

impl<'root> GateDiscovery<'root> {
    fn new(root: &'root Path) -> Self {
        Self {
            root,
            found: Discovery::default(),
        }
    }

    fn read(&mut self, relative: &str) -> io::Result<String> {
        let text = fs::read_to_string(self.root.join(relative))
            .map_err(|error| io::Error::new(error.kind(), format!("{relative}: {error}")))?;
        self.found.inputs.insert(relative.to_owned());
        Ok(text)
    }

    fn malformed(relative: &str, what: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, format!("{relative}: {what}"))
    }

    fn run(mut self) -> io::Result<Discovery> {
        let battery = self.read(BATTERY)?;
        let start = battery
            .find(GATES_BLOCK_START)
            .ok_or_else(|| Self::malformed(BATTERY, "no pre-tag block"))?;
        let block = &battery[start + GATES_BLOCK_START.len()..];
        let end = block
            .find(GATES_BLOCK_END)
            .ok_or_else(|| Self::malformed(BATTERY, "unterminated pre-tag block"))?;
        let mut shell_queue = Vec::new();
        for line in block[..end].lines().map(str::trim) {
            let command = line.strip_suffix("|| exit 1").map_or(line, str::trim_end);
            if command.starts_with("cargo test") {
                let mut words = command.split_whitespace();
                while let Some(word) = words.next() {
                    if word == "--test" {
                        let target = words
                            .next()
                            .ok_or_else(|| Self::malformed(BATTERY, "--test without a target"))?;
                        self.found.targets.insert(target.to_owned());
                    }
                }
            } else if command.starts_with("cargo ") {
                self.found.commands.insert(command.to_owned());
            } else if let Some(script) = command.strip_prefix("bash ") {
                shell_queue.push(
                    script
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
        }
        let runner = self.read(RUNNER)?;
        let list = runner
            .split_once(RUNNER_LIST_START)
            .and_then(|(_, rest)| rest.split_once(')'))
            .ok_or_else(|| Self::malformed(RUNNER, "no REPOSITORY_GATES list"))?
            .0;
        shell_queue.extend(list.split_whitespace().map(str::to_owned));
        shell_queue.push(HOOK_SCRIPT.to_owned());

        let excluded: BTreeSet<&str> = EXCLUDED_INVOCATIONS
            .iter()
            .map(|entry| entry.target)
            .collect();
        let targets: Vec<String> = self.found.targets.iter().cloned().collect();
        for target in targets
            .iter()
            .filter(|target| !excluded.contains(target.as_str()))
        {
            let file = format!("tests/{target}.rs");
            let text = self.read(&file)?;
            let mut files = vec![(file.clone(), text.clone())];
            for module in path_modules(&text) {
                let module_file = format!("tests/{module}");
                if module_file.starts_with("tests/support/") {
                    continue;
                }
                let module_text = self.read(&module_file)?;
                files.push((module_file, module_text));
            }
            for (file, text) in files {
                // Rust tests also name scripts they plant in scratch trees;
                // only a script of this tree is a gate. A runner script that
                // names a missing one is still a discovery failure below.
                let root = self.root;
                shell_queue.extend(
                    script_references(&text)
                        .into_iter()
                        .filter(|script| root.join(script).is_file()),
                );
                self.found.rust_tests.insert(file, test_functions(&text));
            }
        }

        let mut seen = BTreeSet::new();
        while let Some(script) = shell_queue.pop() {
            if !seen.insert(script.clone()) {
                continue;
            }
            let text = self.read(&script)?;
            for id in reject_ids(&text) {
                self.found
                    .shell_rules
                    .entry(id)
                    .or_default()
                    .insert(script.clone());
            }
            shell_queue.extend(script_references(&text));
        }
        Ok(self.found)
    }
}

/// `#[path = "..."]` module files of a Rust target.
fn path_modules(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(PATH_ATTRIBUTE))
        .filter_map(|rest| rest.split_once('"').map(|(path, _)| path.to_owned()))
        .collect()
}

/// Shell scripts named by repository path in a text.
fn script_references(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for root in SHELL_ROOTS {
        let mut rest = text;
        while let Some(index) = rest.find(root) {
            let preceded = rest[..index].chars().next_back();
            let tail = &rest[index..];
            let length = tail
                .find(|character: char| {
                    !(character.is_ascii_alphanumeric() || "/_-.".contains(character))
                })
                .unwrap_or(tail.len());
            let candidate = tail[..length].trim_end_matches('.');
            // A path is the tree's own when it stands alone or follows the
            // repository root variable (`$repo_root/scripts/...`).
            let before = &rest[..index];
            let standalone = preceded
                .is_none_or(|character| !(character.is_ascii_alphanumeric() || character == '/'))
                || ROOT_PREFIXES.iter().any(|prefix| before.ends_with(prefix));
            if standalone
                && (Path::new(candidate)
                    .extension()
                    .is_some_and(|extension| extension == SHELL_EXTENSION)
                    || candidate == HOOK_SCRIPT)
            {
                found.push(candidate.to_owned());
            }
            rest = &tail[root.len()..];
        }
    }
    found
}

/// Rule IDs of `gate_reject <ID>` call sites, skipping the helper's definition.
fn reject_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in text.lines() {
        let code = line.split_once('#').map_or(line, |(code, _)| code);
        let mut rest = code;
        while let Some(index) = rest.find(REJECT) {
            let after = &rest[index + REJECT.len()..];
            let id: String = after
                .trim_start_matches([' ', '\t', '"'])
                .chars()
                .take_while(|character| {
                    character.is_ascii_uppercase()
                        || character.is_ascii_digit()
                        || *character == '-'
                })
                .collect();
            if after.starts_with([' ', '\t'])
                && id
                    .chars()
                    .next()
                    .is_some_and(|first| first.is_ascii_uppercase())
            {
                ids.push(id);
            }
            rest = after;
        }
    }
    ids
}

/// Names of `#[test]` functions, attributes between them allowed.
fn test_functions(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut pending = false;
    for line in text.lines().map(str::trim) {
        if line == "#[test]" {
            pending = true;
        } else if pending && !line.starts_with("#[") {
            if let Some(rest) = line
                .strip_prefix("fn ")
                .or_else(|| line.strip_prefix("async fn "))
            {
                let name: String = rest
                    .chars()
                    .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                    .collect();
                names.push(name);
            }
            pending = false;
        }
    }
    names
}

/// Compares an inventory with a discovery; each finding starts with its rule ID.
struct InventoryCheck<'a> {
    rows: &'a [GateRow],
    excluded: &'a [ExcludedInvocation],
    found: &'a Discovery,
    findings: Vec<String>,
    /// (file, test) → the row that registered it.
    placed: BTreeMap<(String, String), &'static str>,
    shell: BTreeSet<&'static str>,
    commands: BTreeSet<&'static str>,
}

impl<'a> InventoryCheck<'a> {
    fn new(rows: &'a [GateRow], excluded: &'a [ExcludedInvocation], found: &'a Discovery) -> Self {
        Self {
            rows,
            excluded,
            found,
            findings: Vec::new(),
            placed: BTreeMap::new(),
            shell: BTreeSet::new(),
            commands: BTreeSet::new(),
        }
    }

    fn findings(mut self) -> Vec<String> {
        let mut ids = BTreeSet::new();
        for row in self.rows {
            if !ids.insert(row.id) {
                self.findings
                    .push(format!("{}: duplicate inventory row", row.id));
            }
            self.check_row(row);
        }
        self.check_discovered();
        self.findings
    }

    fn place(&mut self, file: &str, test: &str, id: &'static str) {
        if let Some(first) = self.placed.insert((file.to_owned(), test.to_owned()), id) {
            self.findings.push(format!(
                "{id}: {file}::{test} is already registered under {first}"
            ));
        }
    }

    fn check_row(&mut self, row: &GateRow) {
        for (cell, value) in [
            ("owner", row.owner),
            ("invocation", row.invocation),
            ("scope", row.scope),
            ("configuration", row.configuration),
        ] {
            if value.trim().is_empty() {
                self.findings.push(format!("{}: blank {cell} cell", row.id));
            }
        }
        let case_file = match row.site {
            RuleSite::Shell => {
                self.shell.insert(row.id);
                match self.found.shell_rules.get(row.id) {
                    Some(owners) if owners.contains(row.owner) && owners.len() == 1 => {}
                    Some(owners) => self.findings.push(format!(
                        "{}: rejects in {owners:?}, registered in {}",
                        row.id, row.owner
                    )),
                    None => self.findings.push(format!(
                        "{}: registered rule not found in {}",
                        row.id, row.owner
                    )),
                }
                row.driver
            }
            RuleSite::RustTest(test) => {
                if self.has_test(row.owner, test) {
                    self.place(row.owner, test, row.id);
                } else {
                    self.findings.push(format!(
                        "{}: registered test {test} not found in {}",
                        row.id, row.owner
                    ));
                }
                row.owner
            }
            RuleSite::Command(command) => {
                self.commands.insert(command);
                if !self.found.commands.contains(command) {
                    self.findings.push(format!(
                        "{}: registered command not in the pre-tag block: {command}",
                        row.id
                    ));
                }
                row.driver
            }
        };
        for case in row.cases {
            if self.has_test(case_file, case) {
                self.place(case_file, case, row.id);
            } else {
                self.findings.push(format!(
                    "{}: registered case {case} not found in {case_file}",
                    row.id
                ));
            }
        }
    }

    fn check_discovered(&mut self) {
        for (id, owners) in &self.found.shell_rules {
            if !self.shell.contains(id.as_str()) {
                self.findings
                    .push(format!("{id}: unregistered rule in {owners:?}"));
            }
        }
        for (file, tests) in &self.found.rust_tests {
            for test in tests {
                if !self.placed.contains_key(&(file.clone(), test.clone())) {
                    self.findings.push(format!(
                        "{file}::{test}: unregistered test in a gate target"
                    ));
                }
            }
        }
        for command in &self.found.commands {
            if !self.commands.contains(command.as_str()) {
                self.findings
                    .push(format!("{command}: unregistered pre-tag command"));
            }
        }
        for entry in self.excluded {
            if entry.reason.trim().is_empty() {
                self.findings.push(format!(
                    "{}: excluded target without a reason",
                    entry.target
                ));
            }
            if !self.found.targets.contains(entry.target) {
                self.findings.push(format!(
                    "{}: excluded target is not in the pre-tag block",
                    entry.target
                ));
            }
        }
    }

    fn has_test(&self, file: &str, test: &str) -> bool {
        self.found
            .rust_tests
            .get(file)
            .is_some_and(|tests| tests.iter().any(|name| name == test))
    }
}

fn findings_in(root: &Path) -> io::Result<Vec<String>> {
    let found = GateDiscovery::new(root).run()?;
    Ok(InventoryCheck::new(GATE_INVENTORY, EXCLUDED_INVOCATIONS, &found).findings())
}

/// A disposable copy of every file discovery reads in the real tree.
fn copied_inputs(label: &str) -> TestDir {
    let root = workspace_root();
    let found = GateDiscovery::new(&root)
        .run()
        .expect("discover the real tree");
    let copy = TestDir::new(label).expect("create a temporary tree");
    for input in &found.inputs {
        let target: PathBuf = copy.join(input);
        fs::create_dir_all(target.parent().expect("input has a parent"))
            .expect("create input directory");
        fs::copy(root.join(input), &target).expect("copy input");
    }
    copy
}

fn edit(copy: &TestDir, relative: &str, change: impl FnOnce(String) -> String) -> String {
    let path = copy.join(relative);
    let original = fs::read_to_string(&path).expect("read copied input");
    fs::write(&path, change(original.clone())).expect("write changed input");
    original
}

fn assert_only(findings: &[String], id: &str) {
    assert!(
        findings.len() == 1 && findings[0].starts_with(&format!("{id}: ")),
        "expected one finding for {id}, got {findings:#?}"
    );
}

#[test]
fn the_real_tree_matches_the_inventory() {
    let findings = findings_in(&workspace_root()).expect("discover the real tree");
    assert!(
        findings.is_empty(),
        "gate inventory drift:\n{}",
        findings.join("\n")
    );
}

#[test]
fn an_unregistered_rule_in_an_existing_runner_fails_with_its_id() {
    let copy = copied_inputs("gate-index-unregistered");
    let script = "tests/check-shared-cores.sh";
    let original = edit(&copy, script, |text| {
        text.replacen(
            "\nexit \"$GATE_STATUS\"",
            "\ngate_reject SHARED-CORES-PLANTED \"planted\"\nexit \"$GATE_STATUS\"",
            1,
        )
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "SHARED-CORES-PLANTED",
    );
    fs::write(copy.join(script), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn a_removed_rule_with_a_surviving_row_fails_with_its_id() {
    let copy = copied_inputs("gate-index-removed");
    let script = "tests/check-shared-cores.sh";
    let original = edit(&copy, script, |text| {
        text.lines()
            .filter(|line| !line.contains("gate_reject SHARED-CORES-ARC "))
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "SHARED-CORES-ARC",
    );
    fs::write(copy.join(script), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn an_unregistered_rust_test_and_a_renamed_rule_test_each_fail_with_their_id() {
    let copy = copied_inputs("gate-index-rust");
    let file = "tests/gates/no_python.rs";
    let original = edit(&copy, file, |text| {
        text.replacen(
            "fn the_tree_has_no_python(",
            "fn the_tree_is_python_free(",
            1,
        )
    });
    let findings = findings_in(copy.path()).expect("discover the edited copy");
    assert_eq!(findings.len(), 2, "{findings:#?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.starts_with("NO-PYTHON: ")),
        "{findings:#?}"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.starts_with(&format!("{file}::the_tree_is_python_free: "))),
        "{findings:#?}"
    );
    fs::write(copy.join(file), original).expect("restore input");
    assert_eq!(
        findings_in(copy.path()).expect("discover the restored copy"),
        Vec::<String>::new()
    );
}

#[test]
fn an_unregistered_pre_tag_command_fails_with_the_command() {
    let copy = copied_inputs("gate-index-command");
    edit(&copy, BATTERY, |text| {
        text.replacen(
            "  cargo fmt --all --check",
            "  cargo doc --no-deps || exit 1\n  cargo fmt --all --check",
            1,
        )
    });
    assert_only(
        &findings_in(copy.path()).expect("discover the edited copy"),
        "cargo doc --no-deps",
    );
}

#[test]
fn a_missing_gate_input_is_a_discovery_failure_not_a_pass() {
    let copy = copied_inputs("gate-index-missing");
    fs::remove_file(copy.join("tests/check-value-layout.sh")).expect("remove an input");
    let error = findings_in(copy.path()).expect_err("a missing input must not pass");
    assert!(
        error.to_string().contains("tests/check-value-layout.sh"),
        "{error}"
    );
    fs::remove_file(copy.join(GATES_REGISTRY)).expect("remove the registry");
    let error = findings_in(copy.path()).expect_err("a missing registry must not pass");
    assert!(error.to_string().contains(GATES_REGISTRY), "{error}");
}
