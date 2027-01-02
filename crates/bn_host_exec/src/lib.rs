// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Exec.Run` — the one implementation both backends call. This file
//! holds the execution policy the caller hands
//! in, the portable failure codes, and [`run`]: spawn with a closed stdin,
//! capture both streams concurrently under a per-stream ceiling, enforce
//! the wall-clock timeout, and map the exit status. The interpreter provider
//! turns the result into BN values; `bn_rt::exec` turns it into a C-ABI
//! handle. Neither re-implements any of it.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub use bn_types::error_codes::exec::*;

/// How long the call waits, after it ended the process tree, for the capture
/// threads to see end of file. They end at once unless a descendant left the
/// tree (see `bn_os_process`), and then the call must not wait for it.
const READER_GRACE: Duration = Duration::from_secs(2);

/// Reader threads alive now. A reader ends when every holder of its pipe has
/// closed it, so after a timeout that ends the whole process tree the count
/// returns to what it was before the call.
static LIVE_READERS: AtomicUsize = AtomicUsize::new(0);

/// Counts a reader thread from before it starts until it ends.
struct ReaderGuard;

impl ReaderGuard {
    fn new() -> Self {
        LIVE_READERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ReaderGuard {
    fn drop(&mut self) {
        LIVE_READERS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The number of capture threads alive. It exists so a test can show that
/// repeated timeouts leave none behind.
#[doc(hidden)]
#[must_use]
pub fn live_reader_threads() -> usize {
    LIVE_READERS.load(Ordering::SeqCst)
}

/// A process tree the platform contains: the child and what it starts.
pub trait ContainedTree {
    /// Ends every process of the tree; a tree already gone is success.
    ///
    /// # Errors
    ///
    /// The operating-system error.
    fn kill(&self) -> io::Result<()>;

    /// Whether the child ended, without reaping it. Until the core reaps
    /// it, an ended Unix child keeps its process-group id from reuse, so
    /// [`ContainedTree::kill`] and the signal handlers cannot reach another
    /// program's group.
    ///
    /// # Errors
    ///
    /// The operating-system error.
    fn exited(&self, child: &mut Child) -> io::Result<bool>;

    /// Stops naming the tree to the signal handlers. The core calls it
    /// before it reaps the child, and dropping the tree calls it too.
    fn release(&self);
}

/// Open from just before a child is started until it is contained. On Unix a
/// signal that ends the program and arrives inside the window is held until
/// the window closes, when the new child's group is already named to the
/// signal handlers. Dropping the window closes it. A held signal never blocks a
/// second one, which acts at once.
pub trait SpawnWindow {}

/// Why a control starts no child.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpawnRefusal {
    /// A signal is stopping the program or the running turn.
    Stopping,
    /// As many children are live as the signal handlers can end.
    AtCapacity,
}

/// A window that holds nothing back (a control with no signal handlers).
struct NoSpawnWindow;

impl SpawnWindow for NoSpawnWindow {}

/// The operating system's side of a call (process groups, job objects,
/// signals): the core stays safe Rust, and each adapter hands it the
/// implementation (`bn_os_process::OsProcessControl`), as it hands the
/// [`Policy`].
pub trait ProcessControl {
    /// Opens the window [`SpawnWindow`] describes; the core opens it before
    /// the spawn and drops it after [`Self::contain`].
    /// Refused when no child may start now ([`SpawnRefusal`]).
    ///
    /// # Errors
    ///
    /// The reason no child may start.
    fn open_spawn_window(&self) -> Result<Box<dyn SpawnWindow>, SpawnRefusal> {
        Ok(Box::new(NoSpawnWindow))
    }

    /// Prepares `command` so that its child inherits no descriptor but its
    /// three streams. Nothing to do where the system creates descriptors
    /// already marked close-on-exec.
    fn keep_only_streams(&self, _command: &mut Command) {}

    /// Puts a child that was just started, in a process group of its own on
    /// Unix, under containment until the returned tree is dropped.
    ///
    /// # Errors
    ///
    /// The operating-system error when the child cannot be contained.
    fn contain(&self, child: &Child) -> io::Result<Box<dyn ContainedTree>>;

    /// Whether Windows spawns the child suspended (`CREATE_SUSPENDED`) so
    /// [`Self::contain`] can assign it to a job object before resuming it.
    fn starts_suspended(&self) -> bool {
        true
    }
}

/// The execution policy in force for one call. The interpreter reads it from
/// `HostEnv`; the native runtime from its policy ceiling.
#[derive(Clone, Debug)]
pub struct Policy {
    pub allowed: bool,
    /// When present, the only directory whose programs may run (`--sandbox`).
    pub folder: Option<PathBuf>,
    /// Wall-clock ceiling. Policy may reduce; never exceeds 60 s.
    pub timeout: Duration,
    /// Per-stream capture ceiling in bytes. Policy may reduce; never exceeds 16 MiB.
    pub capture_limit: usize,
}

/// A finished child process.
#[derive(Debug)]
pub struct Output {
    /// Exit code, or `-signal` when the child was killed by a signal (Unix),
    /// or `-1` when neither is known.
    pub return_code: i64,
    pub stdout: String,
    pub stderr: String,
}

/// Why a call produced `Error` rather than a result: the fields of the BN
/// `Error` (error.md) both backends build from it unchanged.
#[derive(Debug)]
pub struct Failure {
    pub code: i32,
    program: String,
    cause: String,
}

impl Failure {
    fn new(code: i32, cause: impl Into<String>) -> Self {
        Self {
            code,
            program: String::new(),
            cause: cause.into(),
        }
    }

    /// `Error.Operation`.
    #[must_use]
    pub const fn operation(&self) -> &'static str {
        "HOST.Exec.Run"
    }

    /// `Error.Message`: the program that could not run.
    #[must_use]
    pub fn message(&self) -> String {
        bn_catalog::fill("exec", "run.message", &[("program", &self.program)])
    }

    /// `Error.Cause`: the rule, policy, or operating-system error.
    #[must_use]
    pub fn cause(&self) -> &str {
        &self.cause
    }
}

#[derive(Debug, Default)]
struct StreamCapture {
    bytes: Vec<u8>,
    overflow: bool,
    /// The read error that ended the capture before end of file.
    failure: Option<String>,
}

/// Reads a captured stream to its end, or until it passes the ceiling: the call is
/// over then, and the partial output is dropped ([`StreamCapture::overflow`]).
fn read_pipe<R: Read>(mut pipe: R, capture_limit: usize) -> StreamCapture {
    let mut stream = StreamCapture::default();
    let mut chunk = [0_u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => return stream,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                stream.failure = Some(error.to_string());
                return stream;
            }
            Ok(count) => {
                stream.bytes.extend_from_slice(&chunk[..count]);
                if stream.bytes.len() > capture_limit {
                    stream.bytes.clear();
                    stream.overflow = true;
                    return stream;
                }
            }
        }
    }
}

/// Starts the thread that captures one stream. `overflowed` is set once the stream
/// passed its ceiling.
fn capture<R: Read + Send + 'static>(
    pipe: Option<R>,
    capture_limit: usize,
    overflowed: &Arc<AtomicBool>,
) -> mpsc::Receiver<StreamCapture> {
    let (sender, receiver) = mpsc::channel();
    if let Some(pipe) = pipe {
        let alive = ReaderGuard::new();
        let overflowed = Arc::clone(overflowed);
        thread::spawn(move || {
            let _alive = alive;
            let stream = read_pipe(pipe, capture_limit);
            overflowed.fetch_or(stream.overflow, Ordering::AcqRel);
            let _ = sender.send(stream);
        });
    } else {
        let _ = sender.send(StreamCapture::default());
    }
    receiver
}

/// Waits for one stream's capture until `deadline`. The wall clock runs
/// through pipe end of file (0.7.md, `HOST.Exec` rule 5): a process the child
/// started may keep the pipe open after the child exits, and its output is
/// never dropped — the call ends with `TIMEOUT` instead.
///
/// A stream past its ceiling ends the wait for both with `CAPTURE_LIMIT`.
fn collect(
    capture: &mpsc::Receiver<StreamCapture>,
    deadline: Instant,
    policy: &Policy,
    overflowed: &AtomicBool,
) -> Result<StreamCapture, Failure> {
    loop {
        if overflowed.load(Ordering::Acquire) {
            return Err(Failure::new(
                CAPTURE_LIMIT,
                bn_catalog::fill(
                    "exec",
                    "run.capture_limit",
                    &[("bytes", &policy.capture_limit)],
                ),
            ));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match capture.recv_timeout(remaining.min(WAIT_POLL)) {
            // The next round tells it.
            Ok(stream) if stream.overflow => {}
            Ok(StreamCapture {
                failure: Some(cause),
                ..
            }) => return Err(Failure::new(CAPTURE_FAILED, cause)),
            Ok(stream) => return Ok(stream),
            Err(mpsc::RecvTimeoutError::Timeout) if !remaining.is_zero() => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(Failure::new(
                    TIMEOUT,
                    bn_catalog::fill(
                        "exec",
                        "run.pipe_timeout",
                        &[("timeout_ms", &policy.timeout.as_millis())],
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Failure::new(
                    CAPTURE_FAILED,
                    bn_catalog::text("exec", "run.reader_lost"),
                ));
            }
        }
    }
}

/// Runs `program` with `args` under `policy`.
///
/// # Errors
///
/// Returns a [`Failure`] with one of the portable codes: policy denial (11),
/// an empty program (1), spawn failures (2–4), wait failure (5), invalid
/// UTF-8 (7), capture overflow (8), timeout (9) or a child that could not be
/// terminated after the timeout (10).
pub fn run(
    program: &str,
    args: &[&str],
    policy: &Policy,
    control: &dyn ProcessControl,
) -> Result<Output, Failure> {
    run_checked(program, args, policy, control).map_err(|failure| Failure {
        program: program.to_owned(),
        ..failure
    })
}

/// The program to start. Under `--sandbox` it is the real path of `program`,
/// which must be inside the folder; the name is not searched on `PATH`.
fn permitted(program: &str, policy: &Policy) -> Result<PathBuf, Failure> {
    let path = Path::new(program);
    let Some(folder) = &policy.folder else {
        return Ok(path.to_owned());
    };
    let real = path.canonicalize().or_else(|error| {
        // A name that is not there is a missing program, if its place is inside.
        let (Ok(absolute), Some(name)) = (std::path::absolute(path), path.file_name()) else {
            return Err(error);
        };
        let parent = absolute.parent().ok_or(error)?;
        Ok(parent.canonicalize()?.join(name))
    });
    real.ok()
        .filter(|real: &PathBuf| real.starts_with(folder))
        .ok_or_else(|| {
            Failure::new(
                POLICY_DENIED,
                bn_catalog::text("exec", "policy.outside_folder"),
            )
        })
}

/// Policy and argument rules, before any process exists.
fn check(program: &str, args: &[&str], policy: &Policy) -> Result<(), Failure> {
    if !policy.allowed {
        return Err(Failure::new(
            POLICY_DENIED,
            "the execution policy denies HOST.Exec",
        ));
    }
    if program.is_empty() || program.contains('\0') {
        return Err(Failure::new(
            INVALID_ARGUMENT,
            "the program must be non-empty and contain no NUL",
        ));
    }
    if args.iter().any(|argument| argument.contains('\0')) {
        return Err(Failure::new(INVALID_ARGUMENT, "an argument contains NUL"));
    }
    Ok(())
}

/// Ends a child and reaps it. A kill that fails
/// returns `TERMINATION_FAILED` at once; waiting on a child that is still
/// running would block past the timeout. `kill` is a parameter so a test can
/// make it fail.
fn terminate(child: &mut Child, kill: fn(&mut Child) -> io::Result<()>) -> Result<(), Failure> {
    kill(child).map_err(|error| {
        Failure::new(
            TERMINATION_FAILED,
            bn_catalog::fill("exec", "run.child_kill_failed", &[("cause", &error)]),
        )
    })?;
    child.wait().map(drop).map_err(|error| {
        Failure::new(
            TERMINATION_FAILED,
            bn_catalog::fill("exec", "run.child_reap_failed", &[("cause", &error)]),
        )
    })
}

/// Ends the whole tree, reaps the child, and waits a short,
/// fixed time for the capture threads: with the tree gone every pipe end is
/// closed, so they finish at once.
fn end_tree(
    tree: &dyn ContainedTree,
    child: &mut Child,
    readers: &[&mpsc::Receiver<StreamCapture>],
) -> Result<(), Failure> {
    // The child is killed and reaped even when the tree could not be ended,
    // so a failure never leaves it running unreaped.
    let tree_ended = tree.kill();
    tree.release();
    let child_ended = terminate(child, Child::kill);
    let deadline = Instant::now() + READER_GRACE;
    for reader in readers {
        let _ = reader.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    child_ended?;
    tree_ended.map_err(|error| {
        Failure::new(
            TERMINATION_FAILED,
            bn_catalog::fill("exec", "run.tree_kill_failed", &[("cause", &error)]),
        )
    })
}

/// The pause between two looks at a running call.
const WAIT_POLL: Duration = Duration::from_millis(2);

/// How long a busy program is tried again. The longest wait measured on Linux was
/// 38 ms, on a machine with many more threads than processors; a program that is
/// still busy after this is really being written.
const BUSY_WAIT: Duration = Duration::from_secs(1);
/// The pause between two tries.
const BUSY_POLL: Duration = Duration::from_millis(1);

/// Held while a child is started on Apple systems. Starting one takes several
/// descriptors for a moment, and the usual limit there is low: many threads that
/// start children at once would reach it together, so they take turns. It also
/// keeps the pipes of one child from another whose `ProcessControl` leaves
/// descriptors alone.
fn one_spawn_at_a_time() -> Option<MutexGuard<'static, ()>> {
    static SPAWN: Mutex<()> = Mutex::new(());
    // The lock guards no data, so a thread that panicked with it left nothing wrong.
    cfg!(target_vendor = "apple").then(|| SPAWN.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Starts `command`. The window stays open until the child is contained: a signal
/// that would end the program meanwhile is acted on once the child's group can be
/// reached.
///
/// A program this process has just written may be busy: a child another thread is
/// starting has a copy of every descriptor, the one that wrote the file included,
/// until it runs its own program. The start is tried again for [`BUSY_WAIT`].
fn start(
    command: &mut Command,
    control: &dyn ProcessControl,
) -> Result<(Child, Box<dyn SpawnWindow>), Failure> {
    let deadline = Instant::now() + BUSY_WAIT;
    loop {
        let one_at_a_time = one_spawn_at_a_time();
        let spawn_window = control.open_spawn_window().map_err(|refusal| {
            let key = match refusal {
                SpawnRefusal::Stopping => "run.program_ending",
                SpawnRefusal::AtCapacity => "run.live_groups_full",
            };
            Failure::new(SPAWN_FAILED, bn_catalog::text("exec", key))
        })?;
        let error = match command.spawn() {
            Ok(child) => return Ok((child, spawn_window)),
            Err(error) => error,
        };
        drop(spawn_window);
        drop(one_at_a_time);
        if error.kind() == io::ErrorKind::ExecutableFileBusy && Instant::now() < deadline {
            thread::sleep(BUSY_POLL);
            continue;
        }
        return Err(match error.kind() {
            io::ErrorKind::NotFound => Failure::new(
                PROGRAM_NOT_FOUND,
                format!("no such program at that path or on PATH ({error})"),
            ),
            io::ErrorKind::PermissionDenied => Failure::new(PERMISSION_DENIED, error.to_string()),
            _ => Failure::new(SPAWN_FAILED, error.to_string()),
        });
    }
}

#[allow(clippy::too_many_lines)]
fn run_checked(
    program: &str,
    args: &[&str],
    policy: &Policy,
    control: &dyn ProcessControl,
) -> Result<Output, Failure> {
    check(program, args, policy)?;
    let mut command = Command::new(permitted(program, policy)?);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A process group of its own, whose id is the child's pid, so the
    // timeout can end the child and everything it starts.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // Starts suspended on Windows so the child cannot start any process
    // before it is assigned to its job object.
    #[cfg(windows)]
    if control.starts_suspended() {
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            0x0000_0004, // CREATE_SUSPENDED
        );
    }
    control.keep_only_streams(&mut command);
    let deadline = Instant::now() + policy.timeout;
    let (mut child, spawn_window) = start(&mut command, control)?;
    let tree = match control.contain(&child) {
        Ok(tree) => tree,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::new(
                SPAWN_FAILED,
                bn_catalog::fill("exec", "run.tree_adopt_failed", &[("cause", &error)]),
            ));
        }
    };
    drop(spawn_window);
    let overflowed = Arc::new(AtomicBool::new(false));
    let out_rx = capture(child.stdout.take(), policy.capture_limit, &overflowed);
    let err_rx = capture(child.stderr.take(), policy.capture_limit, &overflowed);

    // The child is reaped only after the tree stopped naming its group.
    loop {
        match tree.exited(&mut child) {
            Ok(true) => break,
            Ok(false) if overflowed.load(Ordering::Acquire) => break,
            Ok(false) if Instant::now() >= deadline => {
                end_tree(tree.as_ref(), &mut child, &[&out_rx, &err_rx])?;
                return Err(Failure::new(
                    TIMEOUT,
                    format!(
                        "the process ran past the {} ms execution timeout and was killed",
                        policy.timeout.as_millis()
                    ),
                ));
            }
            Ok(false) => thread::sleep(WAIT_POLL),
            Err(error) => {
                let cause = match end_tree(tree.as_ref(), &mut child, &[&out_rx, &err_rx]) {
                    Ok(()) => error.to_string(),
                    Err(cleanup) => bn_catalog::fill(
                        "exec",
                        "run.wait_cleanup_failed",
                        &[("wait", &error), ("cleanup", &cleanup.cause())],
                    ),
                };
                return Err(Failure::new(WAIT_FAILED, cause));
            }
        }
    }

    let collected = collect(&out_rx, deadline, policy, &overflowed).and_then(|stdout| {
        collect(&err_rx, deadline, policy, &overflowed).map(|stderr| (stdout, stderr))
    });
    let (stdout, stderr) = match collected {
        Ok(streams) => streams,
        Err(failure) => {
            // Past a limit the tree ends, a process the child started that
            // still holds a pipe included, and the child is reaped.
            if matches!(failure.code, TIMEOUT | CAPTURE_LIMIT) {
                end_tree(tree.as_ref(), &mut child, &[&out_rx, &err_rx])?;
            } else {
                tree.release();
                let _ = child.wait();
            }
            return Err(failure);
        }
    };
    tree.release();
    let status = child
        .wait()
        .map_err(|error| Failure::new(WAIT_FAILED, error.to_string()))?;

    let Ok(stdout) = String::from_utf8(stdout.bytes) else {
        return Err(Failure::new(
            INVALID_UTF8,
            "the program's stdout is not valid UTF-8",
        ));
    };
    let Ok(stderr) = String::from_utf8(stderr.bytes) else {
        return Err(Failure::new(
            INVALID_UTF8,
            "the program's stderr is not valid UTF-8",
        ));
    };
    // A Unix signal death has no exit code: report the negated signal.
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map(|signal| -i64::from(signal))
    };
    #[cfg(not(unix))]
    let signal = None;
    let return_code = status.code().map(i64::from).or(signal).unwrap_or(-1);
    Ok(Output {
        return_code,
        stdout,
        stderr,
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
