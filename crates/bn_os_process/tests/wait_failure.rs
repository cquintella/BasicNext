//! The kernel automatically reaps the leader when SIGCHLD is ignored.
//! The wait failure must still end descendants in the process group.

#![cfg(unix)]

use std::{
    fs,
    time::{Duration, Instant},
};

use bn_host_exec::{Policy, WAIT_FAILED, live_reader_threads};
use bn_os_process::OsProcessControl;

#[test]
#[allow(
    unsafe_code,
    reason = "the test requests kernel auto-reaping in its own process"
)]
fn a_wait_failure_ends_the_process_group() {
    // This integration binary runs just this test. Ignoring SIGCHLD makes
    // waitid report ECHILD once the group leader has exited.
    // SAFETY: SIG_IGN is a valid disposition for SIGCHLD.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR, "ignore SIGCHLD");
    let pid_path = std::env::temp_dir().join(format!("bn-wait-failure-{}", std::process::id()));
    let before = live_reader_threads();
    let result = bn_host_exec::run(
        "/bin/sh",
        &[
            "-c",
            "sleep 30 & echo $! > \"$1\"",
            "sh",
            pid_path.to_str().expect("UTF-8 temporary path"),
        ],
        &Policy {
            allowed: true,
            folder: None,
            timeout: Duration::from_secs(5),
            capture_limit: 1024,
        },
        &OsProcessControl,
    );
    // SAFETY: restore the valid disposition returned by the first call.
    unsafe { libc::signal(libc::SIGCHLD, previous) };
    let pid = fs::read_to_string(&pid_path).expect("descendant PID");
    fs::remove_file(pid_path).expect("remove PID file");
    let deadline = Instant::now() + Duration::from_secs(1);
    while live_reader_threads() > before && Instant::now() < deadline {
        std::thread::yield_now();
    }
    let readers = live_reader_threads();
    if readers > before {
        let pid = pid
            .trim()
            .parse::<libc::pid_t>()
            .expect("valid descendant PID");
        // SAFETY: the helper wrote the PID of the sleeper that still owns the pipe.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    assert_eq!(result.expect_err("waitid failed").code, WAIT_FAILED);
    assert_eq!(readers, before, "a descendant still held an output pipe");
}
