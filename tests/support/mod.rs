#![allow(
    dead_code,
    reason = "shared test support helpers are selectively used by integration targets"
)]

use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

use serde_json::json;
use wait_timeout::ChildExt;

pub mod matrix;
pub mod native_provider;
pub mod prerequisites;
mod unique_directory;
pub mod vector_cells;
pub mod vector_dimension_cells;

static UNIQUE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub fn new(label: &str) -> io::Result<Self> {
        let path = unique_directory::create(&format!("basicnext-{label}"))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, path: impl AsRef<Path>) -> PathBuf {
        self.path.join(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.path));
    }
}

#[derive(Debug)]
pub struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub failure_artifact: Option<PathBuf>,
}

impl ProcessOutput {
    pub fn accept_expected_status(&mut self) {
        if let Some(path) = self.failure_artifact.take() {
            drop(fs::remove_file(path));
        }
    }
}

/// Checks the exact output in the interpreter and both compiled execution modes.
pub fn assert_all_print(label: &str, program: &str, expected: &str) {
    assert_modules_print(label, &[], program, expected);
}

/// [`assert_all_print`] for a program that imports the `modules`, each a file
/// name and its text.
pub fn assert_modules_print(label: &str, modules: &[(&str, &str)], program: &str, expected: &str) {
    in_every_mode(label, modules, program, |how, output| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        assert_eq!(stdout_text(output), expected, "{how}");
    });
}

/// Checks that the program prints `expected` and then stops with `code` in the
/// interpreter and both compiled execution modes.
#[allow(dead_code, reason = "not every test target has a program that stops")]
pub fn assert_all_stop(label: &str, program: &str, expected: &str, code: &str) {
    in_every_mode(label, &[], program, |how, output| {
        output.accept_expected_status();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{how}: {stderr}");
        assert!(
            stderr.contains(&format!("error[{code}]")),
            "{how}: {stderr}"
        );
        assert_eq!(stdout_text(output), expected, "{how}");
    });
}

fn stdout_text(output: &ProcessOutput) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

/// Runs the program with `bni`, `bnc` and `bnc --dynamic-libraries`.
fn in_every_mode(
    label: &str,
    modules: &[(&str, &str)],
    program: &str,
    check: impl Fn(&str, &mut ProcessOutput),
) {
    let time_limit = Duration::from_secs(60);
    let directory = TestDir::new(label).expect("a directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("the program");
    for (name, text) in modules {
        fs::write(directory.join(name), text).expect("a module");
    }
    let checked = |how: &str, command: &mut Command| {
        check(how, &mut run(command, None, time_limit).expect("run"));
    };
    checked("bni", bni().arg("run").arg(&source));
    for options in [&[][..], &["--dynamic-libraries"]] {
        let program = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
        let mut build = bnc();
        build.args(options).arg(&source).arg("-o").arg(&program);
        let output = run(&mut build, None, time_limit).expect("bnc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "bnc {options:?}: {stderr}");
        checked(&format!("bnc {options:?}"), &mut Command::new(&program));
    }
}

pub fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<ProcessOutput> {
    let command_line: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|item| item.to_string_lossy().into_owned())
        .collect();

    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }

    let mut child = command.spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .expect("stdout is piped before spawning the child");
    let mut stderr = child
        .stderr
        .take()
        .expect("stderr is piped before spawning the child");
    let stdout_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });

    if let Some(bytes) = input {
        let mut stdin = child
            .stdin
            .take()
            .expect("stdin is piped when input bytes are provided");
        stdin.write_all(bytes)?;
    }

    let (status, timed_out) = if let Some(status) = child.wait_timeout(timeout)? {
        (status, false)
    } else {
        child.kill()?;
        (child.wait()?, true)
    };
    let stdout = stdout_reader
        .join()
        .map_err(|_| io::Error::other("stdout reader thread panicked"))??;
    let stderr = stderr_reader
        .join()
        .map_err(|_| io::Error::other("stderr reader thread panicked"))??;

    let failure_artifact = if timed_out || !status.success() {
        Some(retain_failure(
            &command_line,
            status,
            timed_out,
            timeout,
            &stdout,
            &stderr,
        )?)
    } else {
        None
    };

    Ok(ProcessOutput {
        status,
        stdout,
        stderr,
        timed_out,
        failure_artifact,
    })
}

fn retain_failure(
    command: &[String],
    status: ExitStatus,
    timed_out: bool,
    timeout: Duration,
    stdout: &[u8],
    stderr: &[u8],
) -> io::Result<PathBuf> {
    let directory = env::var_os("BN_FAILURE_ARTIFACT_DIR")
        .map_or_else(|| workspace_root().join("target/bn-diff"), PathBuf::from);
    fs::create_dir_all(&directory)?;
    let id = UNIQUE_ID.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("bn-diff-{}-{id}.json", std::process::id()));
    let report = json!({
        "command": command,
        "status": if timed_out { "timeout" } else { "failed" },
        "returncode": status.code(),
        "timeout_ms": timeout.as_millis(),
        "stdout": String::from_utf8_lossy(stdout),
        "stderr": String::from_utf8_lossy(stderr),
    });
    fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    Ok(path)
}

/// Removes a product `bnc` built and its companion `<product>.bnbuild.log`:
/// the build writes the log beside the product, so a test that removes only
/// the product leaves the log in `$TMPDIR`.
pub fn remove_product(product: &Path) {
    drop(fs::remove_file(product));
    let mut log = product.as_os_str().to_os_string();
    log.push(".bnbuild.log");
    drop(fs::remove_file(PathBuf::from(log)));
}

pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The environment variable that points a gate rule test at another tree.
pub const GATE_TREE_VARIABLE: &str = "BN_GATE_TREE";

/// The tree a gate rule test reads: the workspace, or the isolated copy the
/// gate harness names in `BN_GATE_TREE` to run the same rule on a changed tree.
pub fn gate_root() -> PathBuf {
    std::env::var_os(GATE_TREE_VARIABLE).map_or_else(workspace_root, PathBuf::from)
}

/// `bni` or `bnc` (`prerequisites::executable`).
pub fn executable_path(name: &str) -> PathBuf {
    prerequisites::executable(&workspace_root(), name)
}

/// A runtime archive (`prerequisites::archive`).
pub fn runtime_archive(library: &str) -> PathBuf {
    prerequisites::archive(&workspace_root(), library)
}

pub fn bni() -> Command {
    Command::new(executable_path("bni"))
}

/// The interactive session binary (`bnr`), for session-turn cells.
pub fn bnr() -> Command {
    Command::new(executable_path("bnr"))
}

/// The C fixture archives the workspace build publishes in its profile
/// folder (`libraries/bn_distribution/build.rs`), with the setting that
/// names each one to `bnc`.
const FIXTURE_ARCHIVES: [(&str, &str); 2] = [
    ("bn_abi_c", "BN_ABI_C_LIB"),
    ("bn_abi_shapes", "BN_ABI_SHAPES_LIB"),
];

/// `bnc` linking the runtime and the C fixture archives of the build under
/// test. Its own search would prefer another profile's copy of a fixture
/// archive (`target/release` first for an optimized build), which may be
/// stale against the pinned runtime.
pub fn bnc() -> Command {
    let mut command = Command::new(executable_path("bnc"));
    command.env("BN_RT_LIB", runtime_archive("bn_rt"));
    let profile = prerequisites::profile_dir(&workspace_root());
    for (archive, setting) in FIXTURE_ARCHIVES {
        let file_name = if cfg!(windows) {
            format!("{archive}.lib")
        } else {
            format!("lib{archive}.a")
        };
        command.env(setting, profile.join(file_name));
    }
    command
}

pub fn compile_native(source: impl AsRef<Path>, directory: &TestDir) -> PathBuf {
    let artifact = directory.join(format!("program{}", env::consts::EXE_SUFFIX));
    let output = run(
        bnc().current_dir(directory.path()).args([
            source.as_ref().as_os_str(),
            "-o".as_ref(),
            artifact.as_os_str(),
        ]),
        None,
        Duration::from_secs(30),
    )
    .expect("run bnc");
    assert!(
        output.status.success(),
        "bnc failed for {}:\n{}",
        source.as_ref().display(),
        String::from_utf8_lossy(&output.stderr)
    );
    artifact
}

/// Runs `source` (either a `.bn` path relative to `workspace_root()` or inline
/// BN source text) on both `bni` and `bnc`, checks identical `stdout`/`stderr`
/// (and that both exit 0 with zero live ARC/library handles at exit), and
/// optionally checks `stdout` against `expected`.
pub fn dual_parity(source: &str, expected: Option<&str>) {
    let dir = TestDir::new("dual-parity").expect("create parity dir");
    let source_path = {
        let candidate = workspace_root().join(source);
        if candidate.is_file() {
            candidate
        } else {
            let inline_path = dir.join("main.bn");
            fs::write(&inline_path, source).expect("write inline parity source");
            inline_path
        }
    };
    let interpreted = run(
        bni().args(["run".as_ref(), source_path.as_os_str()]),
        None,
        Duration::from_secs(30),
    )
    .expect("run bni");
    assert!(
        interpreted.status.success(),
        "bni failed for {source} (status {:?}):\n{}",
        interpreted.status.code(),
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let artifact = compile_native(&source_path, &dir);
    let compiled = run(&mut Command::new(&artifact), None, Duration::from_secs(30))
        .expect("run compiled artifact");
    assert!(
        compiled.status.success(),
        "bnc failed for {source} (status {:?}):\n{}",
        compiled.status.code(),
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        compiled.stdout, interpreted.stdout,
        "stdout mismatch for {source}"
    );
    assert_eq!(
        compiled.stderr, interpreted.stderr,
        "stderr mismatch for {source}"
    );
    let interp_err = String::from_utf8_lossy(&interpreted.stderr);
    let comp_err = String::from_utf8_lossy(&compiled.stderr);
    assert!(
        !interp_err.contains("INVALID_IR") && !comp_err.contains("INVALID_IR"),
        "live handle / ARC invariant failure at exit for {source}"
    );
    if let Some(expected_stdout) = expected {
        assert_eq!(
            String::from_utf8_lossy(&interpreted.stdout),
            expected_stdout,
            "unexpected stdout for {source}"
        );
    }
}

#[macro_export]
macro_rules! assert_dual_parity {
    ($source:expr, $expected:expr $(,)?) => {
        $crate::support::dual_parity($source, Some($expected))
    };
    ($source:expr $(,)?) => {
        $crate::support::dual_parity($source, None)
    };
}

/// Runs git in `directory` with a fixed identity and no signing, so tests
/// can commit in scratch repositories; panics when git fails.
pub fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .current_dir(directory)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(arguments)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
}
