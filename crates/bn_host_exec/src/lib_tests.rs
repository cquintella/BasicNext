use super::*;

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
