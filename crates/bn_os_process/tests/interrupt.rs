// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ctrl-C in an interactive session stops the running work, not the program.

#![allow(clippy::expect_used, reason = "integration test")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long the interrupt may take to reach the flag or end a child.
const DEADLINE: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Waits until `done` holds or the deadline passes; returns whether it held.
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    true
}

#[cfg(unix)]
#[test]
#[allow(unsafe_code, reason = "a signal disposition is set before the test")]
fn an_interrupt_sets_the_flag_and_the_process_goes_on() {
    // A terminal session starts with the default disposition; a test run as
    // a background job inherits SIGINT ignored, which the session keeps
    // ignored on purpose (unit test `an_ignored_interrupt_stays_ignored`).
    // SAFETY: setting a disposition touches no memory of ours.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    let flag = Arc::new(AtomicBool::new(false));
    bn_os_process::cancel_on_interrupt(Arc::clone(&flag));
    let status = std::process::Command::new("kill")
        .arg("-INT")
        .arg(std::process::id().to_string())
        .status()
        .expect("run kill");
    assert!(status.success());
    assert!(
        wait_until(|| flag.load(Ordering::Acquire)),
        "the interrupt set the flag"
    );
}

/// Windows: `CTRL_C_EVENT` reaches every process of a console, the test
/// runner included, so the test runs again as a child with a console of its
/// own (hidden) and raises Ctrl-C there. The child sets the flag, sees a
/// contained `HOST.Exec`-style child end, and exits normally: Ctrl-C did not
/// end it.
#[cfg(windows)]
mod windows {
    use super::{Arc, AtomicBool, Ordering, wait_until};
    use bn_host_exec::ProcessControl;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::System::Console::{
        CTRL_C_EVENT, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
    };

    /// Set in the child run of the test.
    const CHILD_ROLE: &str = "BN_OS_PROCESS_CTRL_C_CHILD";
    const TEST_NAME: &str =
        "windows::ctrl_c_sets_the_flag_ends_a_live_child_and_the_process_goes_on";
    /// A console of its own, without a window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    /// The address the long-running child pings; every locale prints it.
    const ADDRESS: &str = "127.0.0.1";
    /// Printed by the child once every check held.
    const PASSED: &str = "ctrl-c child: flag set, contained child ended, process alive";

    #[test]
    fn ctrl_c_sets_the_flag_ends_a_live_child_and_the_process_goes_on() {
        if std::env::var_os(CHILD_ROLE).is_some() {
            child_role();
            return;
        }
        let output = Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", TEST_NAME, "--nocapture", "--test-threads=1"])
            .env(CHILD_ROLE, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .expect("run the test in a console of its own");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let report = format!(
            "child status: {:?}\nchild stdout:\n{stdout}\nchild stderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success(),
            "the child ended normally; {report}"
        );
        assert!(
            stdout.contains(PASSED),
            "the child ran every check; {report}"
        );
    }

    #[allow(unsafe_code, reason = "console control calls of the test")]
    fn child_role() {
        // SAFETY: a null handler with FALSE only clears an inherited
        // "ignore Ctrl-C" attribute, as SIG_DFL does on Unix.
        unsafe { SetConsoleCtrlHandler(None, FALSE) };
        let flag = Arc::new(AtomicBool::new(false));
        bn_os_process::cancel_on_interrupt(Arc::clone(&flag));

        let mut child = Command::new("ping")
            .args(["-n", "60", ADDRESS])
            .stdout(Stdio::piped())
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .expect("start a long-running child");
        let tree = bn_os_process::OsProcessControl
            .contain(&child)
            .expect("contain the child in a job");
        // A process resumed a moment ago may not have attached its console
        // handler yet; its first line naming the address shows it runs, as
        // a child does by the time a person presses Ctrl-C.
        let mut lines = BufReader::new(child.stdout.take().expect("child stdout")).lines();
        assert!(
            lines.any(|line| line.is_ok_and(|line| line.contains(ADDRESS))),
            "the contained child started"
        );
        assert!(
            child.try_wait().expect("child status").is_none(),
            "the contained child is alive before Ctrl-C"
        );

        // SAFETY: group 0 is every process of this console: this child run
        // and the contained child, nothing else.
        let raised = unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) };
        assert_ne!(
            raised,
            0,
            "raise Ctrl-C: {}",
            std::io::Error::last_os_error()
        );

        assert!(
            wait_until(|| flag.load(Ordering::Acquire)),
            "Ctrl-C set the flag"
        );
        let ended = wait_until(|| child.try_wait().expect("child status").is_some());
        if !ended {
            tree.kill()
                .expect("end the contained child after the failed wait");
        }
        assert!(ended, "Ctrl-C ended the contained child");
        writeln!(std::io::stdout(), "{PASSED}").expect("report the checks");
    }
}
