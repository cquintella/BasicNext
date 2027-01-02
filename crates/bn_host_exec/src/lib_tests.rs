use super::*;

struct DirectTree;

impl ContainedTree for DirectTree {
    fn kill(&self) -> io::Result<()> {
        Ok(())
    }

    fn exited(&self, child: &mut Child) -> io::Result<bool> {
        child.try_wait().map(|status| status.is_some())
    }

    fn release(&self) {}
}

struct DirectProcessControl;

impl ProcessControl for DirectProcessControl {
    fn contain(&self, _child: &Child) -> io::Result<Box<dyn ContainedTree>> {
        Ok(Box::new(DirectTree))
    }

    fn starts_suspended(&self) -> bool {
        false
    }
}

#[cfg(unix)]
struct FailingControl;

#[cfg(unix)]
impl ProcessControl for FailingControl {
    fn contain(&self, _child: &Child) -> io::Result<Box<dyn ContainedTree>> {
        Err(io::Error::other("containment unavailable"))
    }
}

#[cfg(unix)]
struct FailingWaitTree;

#[cfg(unix)]
impl ContainedTree for FailingWaitTree {
    fn kill(&self) -> io::Result<()> {
        Ok(())
    }

    fn exited(&self, _child: &mut Child) -> io::Result<bool> {
        Err(io::Error::other("injected wait failure"))
    }

    fn release(&self) {}
}

#[cfg(unix)]
struct FailingWaitControl;

#[cfg(unix)]
impl ProcessControl for FailingWaitControl {
    fn contain(&self, _child: &Child) -> io::Result<Box<dyn ContainedTree>> {
        Ok(Box::new(FailingWaitTree))
    }
}

fn default_policy() -> Policy {
    Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(5),
        capture_limit: 4096,
    }
}

/// A kill that fails during containment is `TERMINATION_FAILED`, returned
/// at once: the child is still running, so waiting on it would block.
#[test]
fn failed_kill_during_containment_is_termination_failed() {
    fn refuse(_: &mut Child) -> io::Result<()> {
        Err(io::Error::other("injected kill failure"))
    }
    #[cfg(unix)]
    let mut command = Command::new("/bin/sh");
    #[cfg(unix)]
    command.args(["-c", "sleep 30"]);
    #[cfg(windows)]
    let mut command = Command::new("cmd");
    #[cfg(windows)]
    command.args(["/C", "ping -n 31 127.0.0.1 >NUL"]);
    let mut child = command.spawn().expect("spawn a long-running child");
    let start = Instant::now();
    let failure = terminate(&mut child, refuse).unwrap_err();
    assert_eq!(failure.code, TERMINATION_FAILED);
    assert!(failure.cause.contains("injected kill failure"));
    assert!(start.elapsed() < Duration::from_secs(5));
    child.kill().expect("clean up the child");
    child.wait().expect("reap the child");
}

#[test]
fn containment_kills_and_reaps_a_running_child() {
    #[cfg(unix)]
    let mut child = Command::new("/bin/sh")
        .args(["-c", "sleep 30"])
        .spawn()
        .expect("spawn");
    #[cfg(windows)]
    let mut child = Command::new("cmd")
        .args(["/C", "ping -n 31 127.0.0.1 >NUL"])
        .spawn()
        .expect("spawn");
    assert!(terminate(&mut child, Child::kill).is_ok());
    assert!(child.try_wait().expect("status").is_some());
}

#[test]
fn policy_and_argument_checks_reject_denied_empty_and_nul_inputs() {
    let denied = Policy {
        allowed: false,
        ..default_policy()
    };
    let err = run("/bin/sh", &[], &denied, &DirectProcessControl).unwrap_err();
    assert_eq!(err.code, POLICY_DENIED);
    assert_eq!(err.operation(), "HOST.Exec.Run");
    assert!(!err.message().is_empty());
    assert!(!err.cause().is_empty());

    let policy = default_policy();
    let empty = run("", &[], &policy, &DirectProcessControl).unwrap_err();
    assert_eq!(empty.code, INVALID_ARGUMENT);

    let nul_prog = run("a\0b", &[], &policy, &DirectProcessControl).unwrap_err();
    assert_eq!(nul_prog.code, INVALID_ARGUMENT);

    let nul_arg = run(
        "/bin/sh",
        &["ok", "bad\0arg"],
        &policy,
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(nul_arg.code, INVALID_ARGUMENT);
}

#[test]
fn read_pipe_enforces_exact_ceiling_drops_overflow_and_records_io_errors() {
    struct InterruptThenFail {
        step: u8,
    }
    impl Read for InterruptThenFail {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.step += 1;
            match self.step {
                1 => Err(io::Error::from(io::ErrorKind::Interrupted)),
                2 => {
                    buf[..2].copy_from_slice(b"hi");
                    Ok(2)
                }
                _ => Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe broke")),
            }
        }
    }

    let exact = read_pipe(io::Cursor::new(b"abcd".to_vec()), 4);
    assert!(!exact.overflow);
    assert!(exact.failure.is_none());
    assert_eq!(exact.bytes, b"abcd");

    let over = read_pipe(io::Cursor::new(b"abcde".to_vec()), 4);
    assert!(over.overflow);
    assert!(
        over.bytes.is_empty(),
        "partial output must be dropped on overflow"
    );

    let failed = read_pipe(InterruptThenFail { step: 0 }, 16);
    assert!(!failed.overflow);
    assert!(
        failed
            .failure
            .as_deref()
            .is_some_and(|msg| msg.contains("pipe broke")),
        "expected broken-pipe capture failure: {failed:?}"
    );
}

#[test]
fn run_captures_stdout_stderr_exit_code_and_maps_missing_program() {
    let policy = default_policy();
    let missing = run(
        "/nonexistent-bn-host-exec-binary-xyz",
        &[],
        &policy,
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(missing.code, PROGRAM_NOT_FOUND);

    #[cfg(unix)]
    let out = run(
        "/bin/sh",
        &["-c", "printf 'hello out'; printf 'hello err' >&2; exit 7"],
        &policy,
        &DirectProcessControl,
    )
    .expect("run /bin/sh");
    #[cfg(windows)]
    let out = run(
        "cmd",
        &["/C", "echo hello out& echo hello err 1>&2& exit /B 7"],
        &policy,
        &DirectProcessControl,
    )
    .expect("run cmd");

    assert_eq!(out.return_code, 7);
    assert!(out.stdout.contains("hello out"), "stdout: {:?}", out.stdout);
    assert!(out.stderr.contains("hello err"), "stderr: {:?}", out.stderr);
}

#[cfg(unix)]
#[test]
fn run_enforces_capture_limit_invalid_utf8_containment_and_wait_failures() {
    let tight = Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(5),
        capture_limit: 8,
    };
    let overflow = run(
        "/bin/sh",
        &["-c", "printf '0123456789'"],
        &tight,
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(overflow.code, CAPTURE_LIMIT);

    let bad_stdout = run(
        "/bin/sh",
        &["-c", "printf '\\377\\376'"],
        &default_policy(),
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(bad_stdout.code, INVALID_UTF8);

    let bad_stderr = run(
        "/bin/sh",
        &["-c", "printf '\\377\\376' >&2"],
        &default_policy(),
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(bad_stderr.code, INVALID_UTF8);

    let adopt_err = run(
        "/bin/sh",
        &["-c", "exec sleep 30"],
        &default_policy(),
        &FailingControl,
    )
    .unwrap_err();
    assert_eq!(adopt_err.code, SPAWN_FAILED);

    let wait_err = run(
        "/bin/sh",
        &["-c", "exec sleep 30"],
        &default_policy(),
        &FailingWaitControl,
    )
    .unwrap_err();
    assert_eq!(wait_err.code, WAIT_FAILED);
}

#[cfg(unix)]
#[test]
fn run_timeout_kills_child_and_drains_reader_threads() {
    let before = live_reader_threads();
    let short = Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_millis(80),
        capture_limit: 1024,
    };
    let err = run(
        "/bin/sh",
        &["-c", "exec sleep 30"],
        &short,
        &DirectProcessControl,
    )
    .unwrap_err();
    assert_eq!(err.code, TIMEOUT);
    assert!(
        live_reader_threads() <= before,
        "reader threads leaked after timeout: before={before}, after={}",
        live_reader_threads()
    );
}

/// The folder is checked before the program is looked for: a missing name in it
/// is a missing program, and a bare name is never searched on `PATH`.
#[test]
fn a_folder_policy_separates_a_missing_program_from_a_refused_one() {
    let folder = std::env::temp_dir().canonicalize().expect("folder");
    let policy = Policy {
        allowed: true,
        folder: Some(folder.clone()),
        timeout: Duration::from_secs(5),
        capture_limit: 1024,
    };
    let code = |program: &str| {
        run(program, &[], &policy, &DirectProcessControl)
            .expect_err("nothing runs")
            .code
    };
    let missing = folder.join("bn-no-such-program");
    assert_eq!(code(missing.to_str().expect("UTF-8")), PROGRAM_NOT_FOUND);
    let outside = folder.join("..").join("bn-no-such-program");
    assert_eq!(code(outside.to_str().expect("UTF-8")), POLICY_DENIED);
    // The tests run in the directory of the crate, which is outside.
    assert_eq!(code("cargo"), POLICY_DENIED);
}
