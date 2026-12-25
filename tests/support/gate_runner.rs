//! Isolated execution of a production gate checker.
//!
//! A tree is a disposable copy of the source files (`git ls-files`, or a walk
//! outside build output in a copy without git), changed
//! one reversible step at a time. A checker run is classified by exit status
//! and its `gate rule <ID>: <message>` lines: a clean exit with no rule line
//! is clean, a failing exit with rule lines is a rejection, and anything else
//! (a failing exit without a rule, a rule with a clean exit, a signal or a
//! timeout) is a checker failure, never a verdict about the tree.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use sha2::{Digest, Sha256};

use crate::support::{TestDir, run, workspace_root};

const RULE_PREFIX: &str = "gate rule ";
const RULE_SEPARATOR: &str = ": ";
const CHECKER_TIMEOUT: Duration = Duration::from_secs(120);
const REJECTED: i32 = 1;
const BUILD_OUTPUT: &str = "target";
/// In the name of the folder `bnc` builds in, beside the program (`.gitignore` too).
const BNC_BUILD: &str = ".bnbuild-";
/// Version-control metadata: not a source, in a checkout or a copy.
const GIT_DIRECTORY: &str = ".git";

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
    script: PathBuf,
    /// Run the tree's own copy of the script from inside the tree (a
    /// checker that takes no `--root`).
    inside: bool,
}

impl Checker {
    pub fn shell(script: &'static str) -> Self {
        Self {
            script: PathBuf::from(script),
            inside: false,
        }
    }

    pub fn in_tree(script: &'static str) -> Self {
        Self {
            script: PathBuf::from(script),
            inside: true,
        }
    }

    /// A checker that takes `--root`, run from the script at `path` (a copy
    /// in another tree) instead of the workspace's own.
    pub fn at(path: PathBuf) -> Self {
        Self {
            script: path,
            inside: false,
        }
    }

    pub fn run(&self, tree: &Path) -> io::Result<Verdict> {
        let mut command = Command::new("bash");
        // An explicit PATH makes Windows search it before System32, whose
        // `bash.exe` is the WSL launcher, not the Git Bash that runs CI.
        command.env("PATH", std::env::var_os("PATH").unwrap_or_default());
        // A folder of its own: a checker that is killed, or mutated, leaves its
        // scan files there. Git Bash reads a path with `/` separators only.
        let temporary = TestDir::new("checker")?;
        command.env(
            "TMPDIR",
            temporary.path().to_string_lossy().replace('\\', "/"),
        );
        if self.inside {
            command.current_dir(tree).arg(&self.script);
        } else {
            command
                .current_dir(workspace_root())
                .arg(&self.script)
                .arg("--root")
                .arg(tree);
        }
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
        let directory = TestDir::new(label)?;
        let files = SourceFiles::list(&source, pathspecs)?;
        SourceFiles::copy(&source, &files, directory.path())?;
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

/// The source files under some pathspecs: the tracked and the untracked, not
/// ignored ones in a git checkout, or every file outside build output and
/// `.git` in a copy without git (the Windows and WSL test hosts).
pub struct SourceFiles;

impl SourceFiles {
    pub fn list(root: &Path, pathspecs: &[&str]) -> io::Result<Vec<String>> {
        let mut files = if root.join(".git").exists() {
            Self::tracked(root, pathspecs)?
        } else {
            Self::walked(root, pathspecs)?
        };
        // A tracked file deleted in the working tree is not a source.
        files.retain(|relative| root.join(relative).is_file());
        files.sort();
        if files.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no source file under {pathspecs:?}"),
            ));
        }
        Ok(files)
    }

    /// Copies `files` of `root` under `destination`.
    pub fn copy(root: &Path, files: &[String], destination: &Path) -> io::Result<()> {
        Self::visit(root, files, |relative| {
            let to = destination.join(relative);
            fs::create_dir_all(to.parent().unwrap_or(destination))?;
            fs::copy(root.join(relative), &to).map(drop)
        })
    }

    /// Runs `action` on each file. Another job may work in the same checkout, so
    /// an untracked file that vanished since the listing is passed over; any other
    /// failure names its file.
    fn visit(
        root: &Path,
        files: &[String],
        mut action: impl FnMut(&str) -> io::Result<()>,
    ) -> io::Result<()> {
        for relative in files {
            if let Err(error) = action(relative) {
                if !root.join(relative).exists() && Self::is_untracked(root, relative)? {
                    continue;
                }
                return Err(io::Error::new(error.kind(), format!("{relative}: {error}")));
            }
        }
        Ok(())
    }

    /// Whether git does not know the file; without git nobody can tell.
    fn is_untracked(root: &Path, relative: &str) -> io::Result<bool> {
        if !root.join(GIT_DIRECTORY).exists() {
            return Ok(false);
        }
        let known = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["ls-files", "-z", "--cached", "--", relative])
            .output()?;
        Ok(known.status.success() && known.stdout.is_empty())
    }

    fn tracked(root: &Path, pathspecs: &[&str]) -> io::Result<Vec<String>> {
        let listing = Command::new("git")
            .arg("-C")
            .arg(root)
            // Untracked files that are not ignored belong to the tree too: a
            // change is checked before it is committed.
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
            ])
            .args(pathspecs)
            .output()?;
        if !listing.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&listing.stderr).into_owned(),
            ));
        }
        Ok(listing
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect())
    }

    fn walked(root: &Path, pathspecs: &[&str]) -> io::Result<Vec<String>> {
        let mut files = Vec::new();
        let mut pending: Vec<PathBuf> = pathspecs.iter().map(PathBuf::from).collect();
        while let Some(relative) = pending.pop() {
            let path = root.join(&relative);
            if path.is_file() {
                files.push(relative.to_string_lossy().replace('\\', "/"));
            } else if path.is_dir() {
                for entry in fs::read_dir(&path)? {
                    let name = entry?.file_name();
                    let text = name.to_string_lossy();
                    if text == GIT_DIRECTORY || text == BUILD_OUTPUT || text.contains(BNC_BUILD) {
                        continue;
                    }
                    pending.push(relative.join(&*name));
                }
            }
        }
        Ok(files)
    }
}

/// A fingerprint of the source files under some pathspecs, to prove a run
/// changed none of them.
#[derive(Debug, PartialEq, Eq)]
pub struct TrackedState {
    digest: Vec<u8>,
}

impl TrackedState {
    pub fn capture(root: &Path, pathspecs: &[&str]) -> io::Result<Self> {
        let mut hasher = Sha256::new();
        SourceFiles::visit(root, &SourceFiles::list(root, pathspecs)?, |relative| {
            let mut file = File::open(root.join(relative))?;
            hasher.update(relative.as_bytes());
            hasher.update([0]);
            io::copy(&mut file, &mut hasher)?;
            hasher.update([0]);
            Ok(())
        })?;
        Ok(Self {
            digest: hasher.finalize().to_vec(),
        })
    }
}
