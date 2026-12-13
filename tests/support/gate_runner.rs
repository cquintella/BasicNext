//! Isolated execution of a production gate checker.
//!
//! A tree is a disposable copy of tracked sources (`git ls-files`), changed
//! one reversible step at a time. A checker run is classified by exit status
//! and its `gate rule <ID>: <message>` lines: a clean exit with no rule line
//! is clean, a failing exit with rule lines is a rejection, and anything else
//! (a failing exit without a rule, a rule with a clean exit, a signal or a
//! timeout) is a checker failure, never a verdict about the tree.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::support::{TestDir, run, workspace_root};

const RULE_PREFIX: &str = "gate rule ";
const RULE_SEPARATOR: &str = ": ";
const CHECKER_TIMEOUT: Duration = Duration::from_secs(120);
const REJECTED: i32 = 1;

/// One rule line of a checker's report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    pub rule: String,
    pub message: String,
}

/// What one checker run says about a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Rejected(Vec<Rejection>),
    CheckerFailure { status: Option<i32>, stderr: String },
}

impl Verdict {
    /// Classifies an exit status (`None`: killed or timed out) and stderr.
    pub fn classify(status: Option<i32>, stderr: &str) -> Self {
        let rejections: Vec<Rejection> = stderr
            .lines()
            .filter_map(|line| line.strip_prefix(RULE_PREFIX))
            .filter_map(|rest| rest.split_once(RULE_SEPARATOR))
            .map(|(rule, message)| Rejection {
                rule: rule.to_owned(),
                message: message.to_owned(),
            })
            .collect();
        match status {
            Some(0) if rejections.is_empty() => Self::Clean,
            Some(REJECTED) if !rejections.is_empty() => Self::Rejected(rejections),
            _ => Self::CheckerFailure {
                status,
                stderr: stderr.to_owned(),
            },
        }
    }
}

/// A production checker script that takes `--root <tree>`.
pub struct Checker {
    script: &'static str,
}

impl Checker {
    pub fn shell(script: &'static str) -> Self {
        Self { script }
    }

    pub fn run(&self, tree: &Path) -> io::Result<Verdict> {
        let mut command = Command::new("bash");
        // An explicit PATH makes Windows search it before System32, whose
        // `bash.exe` is the WSL launcher, not the Git Bash that runs CI.
        command
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .current_dir(workspace_root())
            .arg(self.script)
            .arg("--root")
            .arg(tree);
        let mut output = run(&mut command, None, CHECKER_TIMEOUT)?;
        output.accept_expected_status();
        let status = if output.timed_out {
            None
        } else {
            output.status.code()
        };
        Ok(Verdict::classify(
            status,
            &String::from_utf8_lossy(&output.stderr),
        ))
    }
}

/// A disposable copy of tracked sources, removed on drop.
pub struct IsolatedTree {
    directory: TestDir,
}

impl IsolatedTree {
    pub fn from_tracked(label: &str, pathspecs: &[&str]) -> io::Result<Self> {
        let source = workspace_root();
        let listing = Command::new("git")
            .arg("-C")
            .arg(&source)
            .args(["ls-files", "-z", "--"])
            .args(pathspecs)
            .output()?;
        if !listing.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&listing.stderr).into_owned(),
            ));
        }
        let directory = TestDir::new(label)?;
        let mut copied = 0_usize;
        for relative in listing
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let relative = String::from_utf8_lossy(relative).into_owned();
            let from = source.join(&relative);
            // A tracked file deleted in the working tree is not a source.
            if !from.is_file() {
                continue;
            }
            let to = directory.join(&relative);
            fs::create_dir_all(to.parent().unwrap_or(directory.path()))?;
            fs::copy(&from, &to)?;
            copied += 1;
        }
        if copied == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no tracked file under {pathspecs:?}"),
            ));
        }
        Ok(Self { directory })
    }

    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    /// Writes `text` at `relative` (`None` removes it) until restored.
    pub fn change(&self, relative: &str, text: Option<&str>) -> io::Result<Change> {
        let path = self.directory.join(relative);
        let original = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        match text {
            Some(text) => {
                fs::create_dir_all(path.parent().unwrap_or(self.root()))?;
                fs::write(&path, text)?;
            }
            None => fs::remove_file(&path)?,
        }
        Ok(Change { path, original })
    }
}

/// One reversible change of an isolated tree.
#[must_use = "a change is undone with restore"]
pub struct Change {
    path: PathBuf,
    original: Option<String>,
}

impl Change {
    pub fn restore(self) -> io::Result<()> {
        match &self.original {
            Some(text) => fs::write(&self.path, text),
            None => fs::remove_file(&self.path),
        }
    }
}

/// The checkout's committed revision and working-tree diff, to prove a run
/// changed neither.
#[derive(Debug, PartialEq, Eq)]
pub struct TrackedState {
    head: Vec<u8>,
    diff: Vec<u8>,
}

impl TrackedState {
    pub fn capture(root: &Path) -> io::Result<Self> {
        let git = |arguments: &[&str]| -> io::Result<Vec<u8>> {
            let output = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(arguments)
                .output()?;
            if output.status.success() {
                Ok(output.stdout)
            } else {
                Err(io::Error::other(
                    String::from_utf8_lossy(&output.stderr).into_owned(),
                ))
            }
        };
        Ok(Self {
            head: git(&["rev-parse", "HEAD"])?,
            diff: git(&["diff", "--binary", "HEAD"])?,
        })
    }
}
