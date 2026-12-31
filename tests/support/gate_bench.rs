//! The C1–C6 engine for gate rules.
//!
//! A table of `GateSpec` rows, one per rule, drives six cases. Each case runs
//! the rule's production checker on one isolated copy of the tracked tree,
//! changed by reversible steps and restored after every run:
//! C1 the tracked tree is clean; C2 a seeded violation is rejected by that
//! rule alone; C3 every rejection names the seeded component; C4 a new
//! workspace member is scanned, or the rule's fixed scope ignores it; C5 a
//! stale exception, configuration or registration is detected; C6 an
//! unavailable input is a checker failure, never a pass or a rule verdict.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use crate::{
    dependency_rules::{DependencyRejection, DependencyRules},
    gate_discovery::{GateDiscovery, InventoryCheck},
    gate_inventory::{CaseId, EXCLUDED_INVOCATIONS, GATE_INVENTORY, RuleSite},
    gate_runner::{Change, Checker, IsolatedTree, Rejection, Verdict},
    support::{GATE_TREE_VARIABLE, TestDir, run, workspace_root},
};

/// Everything the tracked tree holds: one copy serves every row.
const TREE: &[&str] = &["."];
const MANIFEST: &str = "Cargo.toml";
const LOCK: &str = "Cargo.lock";
const LAST_MEMBER: &str = "\"crates/bnr\"]";
pub const PROBE_MEMBER: &str = "crates/bn_gate_probe";
const MEMBER_LIBRARY: &str = "src/lib.rs";
/// A formatted, documented library: the member frame itself breaks no rule.
const MEMBER_LIBRARY_TEXT: &str = "//! A gate probe.\n";
const PROBE_MANIFEST_TEXT: &str = "[package]\nname = \"bn_gate_probe\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n";
const RULE_PREFIX: &str = "gate rule ";
const RULE_TEST_TIMEOUT: Duration = Duration::from_mins(15);
const ALLOWLIST: &str = "scripts/forbidden-deps.allowlist";
const STALE_RULE: &str = "DEPS-ALLOWLIST-STALE";
const HOOK: &str = "scripts/pre-commit";
const HOOK_GIT: &str = "hook.git";
/// Where a workbench's cargo builds go, outside its tree. Never shared:
/// cargo fingerprints a workspace member relative to its workspace, so two
/// copies in one target directory would take each other's build as fresh.
const BENCH_TARGET: &str = "target";
const GIT_IDENTITY: [&str; 4] = [
    "-c",
    "user.name=gate-bench",
    "-c",
    "user.email=gate-bench@invalid",
];

/// The production checker of a rule.
#[derive(Clone, Copy, Debug)]
pub enum Owner {
    /// A shell checker that takes `--root <tree>`.
    Script(&'static str),
    /// A shell checker run from inside the tree (no `--root`).
    InTree(&'static str),
    /// The `bnc` dependency rule.
    Bnc,
    /// The `bn_rt` dependency rule.
    Runtime,
    /// A `#[test]` of a workspace test target, run on the tree through
    /// `BN_GATE_TREE` and its working directory.
    RustTest {
        target: &'static str,
        test: &'static str,
    },
    /// A cargo command run inside the tree. It rejects (for `rule`) when it
    /// fails and its report holds `finding`; any other failure is the
    /// checker's.
    Cargo {
        rule: &'static str,
        args: &'static [&'static str],
        finding: &'static str,
    },
    /// `cargo clippy --workspace --all-targets -- -D warnings`, with every
    /// package of the tracked workspace but `keep` excluded: a member the
    /// tracked workspace does not have is checked, as the battery checks it.
    Clippy {
        rule: &'static str,
        keep: &'static str,
        finding: &'static str,
    },
    /// The pre-commit hook, on the changes the steps made, staged in a
    /// repository whose history is the tracked tree.
    Hook,
}

/// One reversible change of a tree.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    Write(&'static str, &'static str),
    /// A file of `count` copies of one line.
    Lines(&'static str, &'static str, usize),
    /// A copy of a file of the tree.
    Copy(&'static str, &'static str),
    /// A file or a whole directory.
    Remove(&'static str),
    /// Replace the first occurrence of a text in a file.
    Replace(&'static str, &'static str, &'static str),
    /// Add a text at the end of a file.
    Append(&'static str, &'static str),
    /// Replace every occurrence of a text in a file.
    ReplaceAll(&'static str, &'static str, &'static str),
    /// Let cargo record a manifest change in the copy's lock (offline).
    RefreshLock,
}

/// How C4 is exercised.
#[derive(Clone, Copy, Debug)]
pub enum Member {
    /// A new member holding this file is rejected, attributed to the member.
    Included(&'static str, &'static str),
    /// A new member in this directory, holding this file, is rejected.
    IncludedAs(&'static str, &'static str, &'static str),
    /// A new member, changed by these steps, is rejected; every rejection
    /// names the text given.
    Scanned(&'static [Step], &'static str),
    /// The rule's scope is fixed: a new member holding this file draws no
    /// rejection from this rule.
    FixedScope(&'static str, &'static str),
    /// The new member's directory name alone is the violation.
    Named(&'static str),
}

/// How C5 is exercised.
#[derive(Clone, Copy, Debug)]
pub enum Stale {
    /// The seeded violation listed verbatim in the dependency allowlist
    /// passes; once its line moves, the stale record and the violation are
    /// both reported.
    Allowlisted,
    /// These steps make the rule's own configuration or exception list
    /// stale; the row's rule rejects them.
    Configuration(&'static [Step]),
    /// These steps make the rule's configuration stale; the named rule of
    /// the same checker reports it.
    ReportedBy(&'static str, &'static [Step]),
    /// The rule's registration: removing its site leaves its inventory row
    /// behind, which the gate inventory reports with the rule ID.
    Registration,
}

/// How C6 is exercised.
#[derive(Clone, Copy, Debug)]
pub enum Unavailable {
    /// These steps remove a required input.
    Steps(&'static [Step]),
    /// The rule runs on an empty tree: nothing it needs is there.
    EmptyTree,
}

/// One rule's specification.
#[derive(Clone, Copy, Debug)]
pub struct GateSpec {
    pub id: &'static str,
    pub owner: Owner,
    /// C2/C3: steps that seed one violation, and the text every rejection
    /// must name.
    pub violation: &'static [Step],
    pub component: &'static str,
    pub member: Member,
    pub stale: Stale,
    pub unavailable: Unavailable,
}

/// What `with` puts back: file texts (`None`: the file did not exist) and
/// directories moved aside.
struct Snapshot {
    files: Vec<(String, Option<String>)>,
    moved: Vec<(PathBuf, PathBuf)>,
}

/// One isolated copy of the tracked tree, changed and restored per case.
pub struct Workbench {
    tree: IsolatedTree,
    /// Outside the tree: removed directories and the hook's repository.
    aside: TestDir,
    moved: Vec<(PathBuf, PathBuf)>,
    /// Script owners run the tree's own copy of their script, so a mutant
    /// of that copy is the checker.
    tree_checkers: bool,
}

impl Workbench {
    pub fn new() -> Self {
        Self {
            tree: IsolatedTree::from_tracked("gate-bench", TREE).expect("copy the tracked tree"),
            aside: TestDir::new("gate-bench-aside").expect("bench scratch directory"),
            moved: Vec::new(),
            tree_checkers: false,
        }
    }

    /// A workbench whose script checkers are the copies in its tree.
    pub fn with_tree_checkers() -> Self {
        Self {
            tree_checkers: true,
            ..Self::new()
        }
    }

    pub fn root(&self) -> &Path {
        self.tree.root()
    }

    /// The verdict of `owner` on `root`.
    fn verdict_on(&self, owner: Owner, root: &Path) -> Verdict {
        match owner {
            Owner::Script(script) if self.tree_checkers => Checker::at(self.root().join(script))
                .run(root)
                .unwrap_or_else(failure),
            Owner::Script(script) => Checker::shell(script).run(root).unwrap_or_else(failure),
            Owner::InTree(script) => Checker::in_tree(script).run(root).unwrap_or_else(failure),
            Owner::Bnc => dependency_verdict(DependencyRules::new(root).bnc()),
            Owner::Runtime => dependency_verdict(DependencyRules::new(root).runtime()),
            Owner::RustTest { target, test } => rust_test(target, test, root),
            Owner::Cargo {
                rule,
                args,
                finding,
            } => {
                let mut command = Command::new(cargo());
                command.current_dir(root).args(args);
                cargo_verdict(rule, finding, &mut command)
            }
            Owner::Clippy {
                rule,
                keep,
                finding,
            } => match clippy_command(keep, root, &self.aside.join(BENCH_TARGET)) {
                Ok(mut command) => cargo_verdict(rule, finding, &mut command),
                Err(error) => failure(error),
            },
            Owner::Hook => self.hook(root).unwrap_or_else(failure),
        }
    }

    /// Replaces the one occurrence of `from` in the copy's `file` with `to`,
    /// until the change is restored. A `from` found zero or several times
    /// is an error: a mutation must change exactly what it names.
    pub fn mutate(&self, file: &str, from: &str, to: &str) -> io::Result<Change> {
        let text = fs::read_to_string(self.root().join(file))?;
        let found = text.matches(from).count();
        if found != 1 {
            return Err(io::Error::other(format!(
                "{file}: the mutated text occurs {found} times"
            )));
        }
        self.tree.change(file, Some(&text.replacen(from, to, 1)))
    }

    pub fn verdict(&self, owner: Owner) -> Verdict {
        self.verdict_on(owner, self.root())
    }

    /// Applies steps, takes the verdict, and restores the tree.
    pub fn with(&mut self, owner: Owner, steps: &[Step]) -> Verdict {
        if matches!(owner, Owner::Hook)
            && let Err(error) = self.hook_repository(self.root())
        {
            return failure(error);
        }
        let files = self.snapshot(steps);
        for step in steps {
            self.apply(*step);
        }
        let verdict = self.verdict(owner);
        let moved = std::mem::take(&mut self.moved);
        self.restore(Snapshot { files, moved });
        verdict
    }

    /// The hook on the tree's changes: the tracked tree is the history (made
    /// once), every change is staged, and the index is reset afterwards.
    /// The repository lives outside the tree, so other rules never see it.
    fn hook(&self, root: &Path) -> io::Result<Verdict> {
        let git_dir = self.hook_repository(root)?;
        hook_git(root, &git_dir, &["add", "--all"])?;
        let output = Command::new("bash")
            // An explicit PATH makes Windows search it before System32, whose
            // `bash.exe` is the WSL launcher, not Git Bash.
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_DIR", &git_dir)
            .env("GIT_WORK_TREE", root)
            .current_dir(root)
            .arg(HOOK)
            .output();
        hook_git(root, &git_dir, &["reset", "--quiet"])?;
        let output = output?;
        Ok(Verdict::classify(
            output.status.code(),
            &String::from_utf8_lossy(&output.stderr),
        ))
    }

    /// The hook's repository, its history the tree as it stands now: made
    /// before any step changes the tree, so the steps are what is staged.
    fn hook_repository(&self, root: &Path) -> io::Result<PathBuf> {
        let git_dir = self.aside.join(HOOK_GIT);
        if !git_dir.exists() {
            hook_git(root, &git_dir, &["init", "--quiet"])?;
            hook_git(root, &git_dir, &["add", "--all"])?;
            hook_git(
                root,
                &git_dir,
                &[
                    "commit",
                    "--quiet",
                    "--no-verify",
                    "--message",
                    "tracked tree",
                ],
            )?;
        }
        Ok(git_dir)
    }

    fn snapshot(&self, steps: &[Step]) -> Vec<(String, Option<String>)> {
        let mut files: Vec<&str> = steps
            .iter()
            .map(|step| match step {
                Step::Write(file, _)
                | Step::Lines(file, _, _)
                | Step::Copy(_, file)
                | Step::Remove(file)
                | Step::Replace(file, _, _)
                | Step::Append(file, _)
                | Step::ReplaceAll(file, _, _) => *file,
                Step::RefreshLock => LOCK,
            })
            .collect();
        files.sort_unstable();
        files.dedup();
        files
            .into_iter()
            .map(|file| {
                (
                    file.to_owned(),
                    fs::read_to_string(self.root().join(file)).ok(),
                )
            })
            .collect()
    }

    fn restore(&self, snapshot: Snapshot) {
        for (from, to) in snapshot.moved.into_iter().rev() {
            fs::rename(to, from).expect("move a removed directory back");
        }
        for (file, text) in snapshot.files.into_iter().rev() {
            let path = self.root().join(&file);
            match text {
                Some(text) => {
                    fs::create_dir_all(path.parent().expect("parent")).expect("recreate directory");
                    fs::write(&path, text).expect("restore file");
                }
                None if path.is_file() => fs::remove_file(&path).expect("remove added file"),
                None => {}
            }
        }
        let probe = self.root().join(PROBE_MEMBER);
        if probe.exists() {
            fs::remove_dir_all(probe).expect("remove the probe member");
        }
    }

    fn apply(&mut self, step: Step) {
        let root = self.root().to_owned();
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
            fs::write(path, text).expect("write file");
        };
        match step {
            Step::Write(file, text) => write(file, text),
            Step::Lines(file, line, count) => write(file, &format!("{line}\n").repeat(count)),
            Step::Copy(from, to) => {
                write(
                    to,
                    &fs::read_to_string(root.join(from)).expect("read the copied file"),
                );
            }
            Step::Remove(file) => {
                let path = root.join(file);
                if path.is_dir() {
                    let aside = self.aside.join(format!("removed-{}", self.moved.len()));
                    fs::rename(&path, &aside).expect("move a directory aside");
                    self.moved.push((path, aside));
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
            Step::Append(file, text) => {
                let path = root.join(file);
                let mut kept = fs::read_to_string(&path).expect("read file");
                if !kept.is_empty() && !kept.ends_with('\n') {
                    kept.push('\n');
                }
                fs::write(&path, kept + text).expect("write file");
            }
            Step::ReplaceAll(file, from, to) => {
                let path = root.join(file);
                let text = fs::read_to_string(&path).expect("read file");
                assert!(text.contains(from), "{file} does not contain {from:?}");
                fs::write(&path, text.replace(from, to)).expect("write file");
            }
            Step::RefreshLock => {
                let output = Command::new(cargo())
                    .current_dir(&root)
                    // Re-resolves the lock without downloading: `metadata` would fetch
                    // every target's crates, absent from a host's cache.
                    .args(["update", "--workspace", "--offline", "--quiet"])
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
}

impl Default for Workbench {
    fn default() -> Self {
        Self::new()
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed by name to unwrap_or_else, which hands over the error"
)]
fn failure(error: io::Error) -> Verdict {
    Verdict::CheckerFailure {
        status: None,
        stderr: error.to_string(),
    }
}

fn dependency_verdict(result: io::Result<Vec<DependencyRejection>>) -> Verdict {
    match result {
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
        Err(error) => failure(error),
    }
}

fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// The built executable of a workspace test target, built once per run.
fn test_executable(target: &'static str) -> io::Result<PathBuf> {
    static BUILT: OnceLock<Mutex<BTreeMap<&'static str, PathBuf>>> = OnceLock::new();
    let mut built = BUILT
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(executable) = built.get(target) {
        return Ok(executable.clone());
    }
    let output = Command::new(cargo())
        .current_dir(workspace_root())
        .args([
            "test",
            "--locked",
            "--offline",
            "--no-run",
            "--message-format=json",
            "--test",
            target,
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    let executable = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == target && message["profile"]["test"] == true)
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no executable for test target {target}"),
            )
        })?;
    built.insert(target, executable.clone());
    Ok(executable)
}

/// Runs one test of a workspace test target on `root`. Exactly one test
/// must run; its failure is a rejection only when it names a rule.
fn rust_test(target: &'static str, test: &str, root: &Path) -> Verdict {
    let executable = match test_executable(target) {
        Ok(executable) => executable,
        Err(error) => return failure(error),
    };
    let mut command = Command::new(executable);
    command
        .current_dir(root)
        .env(GATE_TREE_VARIABLE, root)
        .args(["--exact", test, "--test-threads=1"]);
    let mut output = match run(&mut command, None, RULE_TEST_TIMEOUT) {
        Ok(output) => output,
        Err(error) => return failure(error),
    };
    output.accept_expected_status();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report = format!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    let ran_one = stdout.lines().any(|line| line.trim() == "running 1 test");
    if output.timed_out || !ran_one {
        return Verdict::CheckerFailure {
            status: None,
            stderr: report,
        };
    }
    if output.status.success() {
        return Verdict::Clean;
    }
    let rejections = rule_lines(&report);
    if rejections.is_empty() {
        Verdict::CheckerFailure {
            status: output.status.code(),
            stderr: report,
        }
    } else {
        Verdict::Rejected(rejections)
    }
}

/// Every `gate rule ID: message` in a test's report; the message runs to
/// the end of the report, so it carries the details printed after it.
fn rule_lines(text: &str) -> Vec<Rejection> {
    text.match_indices(RULE_PREFIX)
        .filter_map(|(index, _)| {
            let rest = &text[index + RULE_PREFIX.len()..];
            let (rule, message) = rest.split_once(": ")?;
            let named = !rule.is_empty()
                && rule.chars().all(|character| {
                    character.is_ascii_uppercase() || character.is_ascii_digit() || character == '-'
                });
            named.then(|| Rejection {
                rule: rule.to_owned(),
                message: message.to_owned(),
            })
        })
        .collect()
}

/// A cargo command's verdict: success is clean; a failure whose report
/// holds `finding` is a rejection carrying the report; anything else is
/// the checker's failure.
fn cargo_verdict(rule: &'static str, finding: &str, command: &mut Command) -> Verdict {
    let output = match command.output() {
        Ok(output) => output,
        Err(error) => return failure(error),
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        Verdict::Clean
    } else if text.contains(finding) {
        Verdict::Rejected(vec![Rejection {
            rule: rule.to_owned(),
            message: text,
        }])
    } else {
        Verdict::CheckerFailure {
            status: output.status.code(),
            stderr: text,
        }
    }
}

/// The packages of the tracked workspace, read once.
fn tracked_packages() -> io::Result<&'static [String]> {
    static PACKAGES: OnceLock<Vec<String>> = OnceLock::new();
    if let Some(packages) = PACKAGES.get() {
        return Ok(packages);
    }
    let output = Command::new(cargo())
        .current_dir(workspace_root())
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(io::Error::other)?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or_else(|| io::Error::other("cargo metadata lists no packages"))?
        .iter()
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect();
    Ok(PACKAGES.get_or_init(|| packages))
}

fn clippy_command(keep: &str, root: &Path, target: &Path) -> io::Result<Command> {
    let mut command = Command::new(cargo());
    command
        .current_dir(root)
        .env("CARGO_TARGET_DIR", target)
        .args([
            "clippy",
            "--locked",
            "--offline",
            "--workspace",
            "--all-targets",
        ]);
    for package in tracked_packages()?
        .iter()
        .filter(|package| *package != keep)
    {
        command.args(["--exclude", package]);
    }
    command.args(["--", "-D", "warnings"]);
    Ok(command)
}

/// Steps that add a real workspace member holding one file.
pub fn member_steps(directory: &'static str, file: &'static str, text: &'static str) -> Vec<Step> {
    let mut steps = member_frame(directory);
    steps.insert(
        steps.len() - 1,
        Step::Write(leak(format!("{directory}/{file}")), text),
    );
    steps
}

/// A member's manifest, an empty library, and its workspace registration.
fn member_frame(directory: &'static str) -> Vec<Step> {
    let package = directory.rsplit('/').next().expect("member name");
    vec![
        Step::Write(
            leak(format!("{directory}/Cargo.toml")),
            leak(PROBE_MANIFEST_TEXT.replace("bn_gate_probe", package)),
        ),
        Step::Write(
            leak(format!("{directory}/{MEMBER_LIBRARY}")),
            MEMBER_LIBRARY_TEXT,
        ),
        Step::Replace(
            MANIFEST,
            LAST_MEMBER,
            leak(format!("\"crates/bnr\", \"{directory}\"]")),
        ),
    ]
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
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

fn needs_lock(owner: Owner) -> bool {
    matches!(
        owner,
        Owner::InTree(_)
            | Owner::Bnc
            | Owner::Runtime
            | Owner::Cargo { .. }
            | Owner::Clippy { .. }
            | Owner::Hook
    )
}

/// Runs one case for every row and fails once, naming each failed row.
fn every_row(specs: &[GateSpec], id: CaseId) {
    every_verdict(specs, |spec, bench| {
        let failed = case(spec, id, bench).err();
        failed.map(|problem| (id, problem)).into_iter().collect()
    });
}

/// Runs `check`, which gives the failed cases of a row, for every row.
fn every_verdict(
    specs: &[GateSpec],
    check: impl Fn(&GateSpec, &mut Workbench) -> Vec<(CaseId, String)>,
) {
    let mut bench = Workbench::new();
    let mut failures = Vec::new();
    for spec in specs {
        for (id, problem) in check(spec, &mut bench) {
            failures.push(format!("{} {id:?}: {problem}", spec.id));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// One case of one row on `bench`: `Err` names what the case saw.
pub fn case(spec: &GateSpec, id: CaseId, bench: &mut Workbench) -> Result<(), String> {
    match id {
        CaseId::C1 => c1(spec, bench),
        CaseId::C2 => c2(spec, bench),
        CaseId::C3 => c3(spec, bench),
        CaseId::C4 => c4(spec, bench),
        CaseId::C5 => c5(spec, bench),
        CaseId::C6 => c6(spec, bench),
    }
}

pub fn c1_the_tracked_tree_is_clean(specs: &[GateSpec]) {
    every_row(specs, CaseId::C1);
}

fn c1(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    match bench.verdict(spec.owner) {
        Verdict::Clean => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

/// C2 and C3 look at one and the same verdict, so each row runs its checker
/// once for both.
pub fn c2_c3_a_seeded_violation_is_rejected_by_its_rule_alone_naming_the_component(
    specs: &[GateSpec],
) {
    every_verdict(specs, |spec, bench| {
        let verdict = bench.with(spec.owner, spec.violation);
        let alone = rejected_alone(spec, &verdict).map_err(|problem| (CaseId::C2, problem));
        let named = component_named(spec, &verdict).map_err(|problem| (CaseId::C3, problem));
        [alone, named].into_iter().filter_map(Result::err).collect()
    });
}

fn c2(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    rejected_alone(spec, &bench.with(spec.owner, spec.violation))
}

fn rejected_alone(spec: &GateSpec, verdict: &Verdict) -> Result<(), String> {
    let found = rules(verdict);
    if !found.is_empty() && found.iter().all(|rule| *rule == spec.id) {
        Ok(())
    } else {
        Err(format!("{verdict:?}"))
    }
}

fn c3(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    component_named(spec, &bench.with(spec.owner, spec.violation))
}

fn component_named(spec: &GateSpec, verdict: &Verdict) -> Result<(), String> {
    match verdict {
        Verdict::Rejected(rejections) if names(rejections, spec.id, spec.component) => Ok(()),
        other => Err(format!(
            "expected rejections naming {}: {other:?}",
            spec.component
        )),
    }
}

/// A component is matched with `/` separators: cargo, rustfmt and paths a
/// checker joins print `\` on Windows.
fn names(rejections: &[Rejection], rule: &str, component: &str) -> bool {
    rejections.iter().all(|rejection| {
        rejection.rule == rule && rejection.message.replace('\\', "/").contains(component)
    })
}

pub fn c4_a_new_member_is_scanned_or_explicitly_out_of_scope(specs: &[GateSpec]) {
    every_row(specs, CaseId::C4);
}

fn c4(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    let (mut steps, expect_rejection, component) = match spec.member {
        Member::Included(file, text) => {
            (member_steps(PROBE_MEMBER, file, text), true, PROBE_MEMBER)
        }
        Member::IncludedAs(directory, file, text) => {
            (member_steps(directory, file, text), true, directory)
        }
        Member::Scanned(extra, component) => {
            let mut steps = member_frame(PROBE_MEMBER);
            steps.extend_from_slice(extra);
            (steps, true, component)
        }
        Member::FixedScope(file, text) => {
            (member_steps(PROBE_MEMBER, file, text), false, PROBE_MEMBER)
        }
        Member::Named(directory) => (
            member_steps(directory, MEMBER_LIBRARY, "pub fn probe() {}\n"),
            true,
            directory,
        ),
    };
    if needs_lock(spec.owner) {
        steps.push(Step::RefreshLock);
    }
    let verdict = bench.with(spec.owner, &steps);
    remove_members(bench.root(), &steps).map_err(|error| error.to_string())?;
    match (&verdict, expect_rejection) {
        (Verdict::Rejected(rejections), true) if names(rejections, spec.id, component) => Ok(()),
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
}

/// Removes the member directories the steps created (their manifests).
fn remove_members(root: &Path, steps: &[Step]) -> io::Result<()> {
    for step in steps {
        if let Step::Write(file, _) = step
            && let Some(directory) = file.strip_suffix("/Cargo.toml")
            && root.join(directory).exists()
        {
            fs::remove_dir_all(root.join(directory))?;
        }
    }
    Ok(())
}

pub fn c5_a_stale_exception_configuration_or_registration_is_detected(specs: &[GateSpec]) {
    every_row(specs, CaseId::C5);
}

fn c5(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    match spec.stale {
        Stale::Allowlisted => allowlisted_record_goes_stale(spec, bench),
        Stale::Configuration(steps) => reported_by(bench, spec.owner, spec.id, steps),
        Stale::ReportedBy(rule, steps) => reported_by(bench, spec.owner, rule, steps),
        Stale::Registration => registration_is_stale(spec.id),
    }
}

fn reported_by(
    bench: &mut Workbench,
    owner: Owner,
    rule: &str,
    steps: &[Step],
) -> Result<(), String> {
    let verdict = bench.with(owner, steps);
    if rules(&verdict).contains(&rule) {
        Ok(())
    } else {
        Err(format!("expected {rule}: {verdict:?}"))
    }
}

pub fn c6_an_unavailable_input_is_a_checker_failure(specs: &[GateSpec]) {
    every_row(specs, CaseId::C6);
}

fn c6(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    let verdict = match spec.unavailable {
        Unavailable::Steps(steps) => bench.with(spec.owner, steps),
        Unavailable::EmptyTree => {
            let empty = TestDir::new("gate-bench-empty").map_err(|error| error.to_string())?;
            bench.verdict_on(spec.owner, empty.path())
        }
    };
    match verdict {
        Verdict::CheckerFailure { .. } => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

/// C5 for an allowlisted dependency rule.
fn allowlisted_record_goes_stale(spec: &GateSpec, bench: &mut Workbench) -> Result<(), String> {
    let record = match bench.with(spec.owner, spec.violation) {
        Verdict::Rejected(rejections) => rejections[0]
            .message
            .split_once("): ")
            .map(|(_, record)| record.to_owned())
            .ok_or("no record in the message")?,
        other => return Err(format!("no record to allowlist: {other:?}")),
    };
    let line = leak(format!("{record}\n"));
    let mut listed: Vec<Step> = spec.violation.to_vec();
    listed.push(Step::Write(ALLOWLIST, line));
    match bench.with(spec.owner, &listed) {
        Verdict::Clean => {}
        other => return Err(format!("an exact allowlist record must pass: {other:?}")),
    }
    // The same violation one line lower: its record no longer matches.
    let mut moved: Vec<Step> = spec
        .violation
        .iter()
        .map(|step| match *step {
            Step::Write(file, text) => Step::Write(file, leak(format!("\n{text}"))),
            Step::Replace(file, from, to) => Step::Replace(file, from, leak(format!("{from}{to}"))),
            other => other,
        })
        .collect();
    moved.push(Step::Write(ALLOWLIST, line));
    let verdict = bench.with(spec.owner, &moved);
    let found = rules(&verdict);
    if found.contains(&STALE_RULE) && found.contains(&spec.id) {
        Ok(())
    } else {
        Err(format!(
            "moved violation in {}: {verdict:?}",
            spec.component
        ))
    }
}

/// C5 at registration: removing the rule's site from a copy of the gate
/// inputs leaves its row behind; the inventory check names the rule.
fn registration_is_stale(id: &str) -> Result<(), String> {
    let text_error = |error: io::Error| error.to_string();
    let root = workspace_root();
    let found = GateDiscovery::new(&root).run().map_err(text_error)?;
    let copy = TestDir::new("gate-bench-registration").map_err(text_error)?;
    for input in &found.inputs {
        let target = copy.join(input);
        fs::create_dir_all(target.parent().expect("parent")).map_err(text_error)?;
        fs::copy(root.join(input), &target).map_err(text_error)?;
    }
    let row = GATE_INVENTORY
        .iter()
        .find(|row| row.id == id)
        .ok_or("no inventory row")?;
    let owner = copy.join(row.owner);
    let text = fs::read_to_string(&owner).map_err(text_error)?;
    let changed = match row.site {
        RuleSite::Shell => {
            let marker = format!("gate_reject {id} ");
            text.lines()
                .filter(|line| !line.contains(&marker))
                .collect::<Vec<_>>()
                .join("\n")
        }
        RuleSite::RustTest(rule_test) => text.replacen(
            &format!("fn {rule_test}("),
            &format!("fn {rule_test}_renamed("),
            1,
        ),
        RuleSite::Command(command) => text.replacen(command, "true", 1),
        RuleSite::Harness => return Err("a harness row is not a rule".to_owned()),
    };
    fs::write(&owner, changed).map_err(text_error)?;
    let found = GateDiscovery::new(copy.path()).run().map_err(text_error)?;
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

/// Runs git on the hook's repository, whose work tree is `root`.
fn hook_git(root: &Path, git_dir: &Path, arguments: &[&str]) -> io::Result<()> {
    let output = Command::new("git")
        .env("GIT_DIR", git_dir)
        .env("GIT_WORK_TREE", root)
        .current_dir(root)
        .args(GIT_IDENTITY)
        .args(arguments)
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}
