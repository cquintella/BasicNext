// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bn_host_exec::run` with the operating system's process control: policy
//! and argument rules, capture, ceilings, timeouts and pipes held open by
//! descendants.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[cfg(unix)]
use bn_host_exec::{CAPTURE_LIMIT, TIMEOUT};
use bn_host_exec::{INVALID_ARGUMENT, Output, POLICY_DENIED, PROGRAM_NOT_FOUND, Policy};
use bn_os_process::OsProcessControl;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

fn run(program: &str, args: &[&str], policy: &Policy) -> Result<Output, bn_host_exec::Failure> {
    bn_host_exec::run(program, args, policy, &OsProcessControl)
}

fn policy() -> Policy {
    Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(5),
        capture_limit: 64,
    }
}

#[test]
fn denied_policy_is_code_11_before_any_spawn() {
    let denied = Policy {
        allowed: false,
        ..policy()
    };
    let failure = run("definitely-not-a-program", &[], &denied).unwrap_err();
    assert_eq!(failure.code, POLICY_DENIED);
}

#[test]
fn empty_program_is_invalid_argument() {
    assert_eq!(run("", &[], &policy()).unwrap_err().code, INVALID_ARGUMENT);
}

#[test]
fn missing_program_is_code_2() {
    let failure = run("bn-host-exec-no-such-program", &[], &policy()).unwrap_err();
    assert_eq!(failure.code, PROGRAM_NOT_FOUND);
    assert_eq!(failure.operation(), "HOST.Exec.Run");
    assert_eq!(
        failure.message(),
        "cannot run \"bn-host-exec-no-such-program\""
    );
    assert!(
        failure
            .cause()
            .starts_with("no such program at that path or on PATH")
    );
}

#[cfg(unix)]
#[test]
fn captures_streams_status_and_enforces_the_ceiling() {
    let ok = run(
        "/bin/sh",
        &["-c", "printf out; printf err >&2; exit 7"],
        &policy(),
    )
    .unwrap();
    assert_eq!(
        (ok.return_code, ok.stdout.as_str(), ok.stderr.as_str()),
        (7, "out", "err")
    );
    let over = run("/bin/sh", &["-c", "head -c 65 /dev/zero"], &policy()).unwrap_err();
    assert_eq!(over.code, CAPTURE_LIMIT);
    let slow = Policy {
        timeout: Duration::from_millis(50),
        ..policy()
    };
    assert_eq!(
        run("/bin/sh", &["-c", "sleep 5"], &slow).unwrap_err().code,
        TIMEOUT
    );
}

#[cfg(unix)]
#[test]
fn background_grandchild_pipe_does_not_deadlock_execution() {
    let fast = Policy {
        timeout: Duration::from_secs(3),
        ..policy()
    };
    let start = Instant::now();
    let res = run(
        "/bin/sh",
        &["-c", "(sleep 5 >/dev/null 2>&1 &) && printf finished"],
        &fast,
    )
    .unwrap();
    assert_eq!(res.stdout, "finished");
    assert!(start.elapsed() < Duration::from_secs(2));
}

/// A process the child started keeps stdout open after the child exits:
/// its output is kept, not dropped as an empty
/// success.
#[cfg(unix)]
#[test]
fn output_held_open_by_a_grandchild_is_kept() {
    let held = run("/bin/sh", &["-c", "printf hello; sleep 1 &"], &policy()).unwrap();
    assert_eq!((held.return_code, held.stdout.as_str()), (0, "hello"));
}

/// A pipe still open at the deadline ends the call with `TIMEOUT` (0.7.md,
/// `HOST.Exec` rule 5: the wall clock runs through pipe end of file).
#[cfg(unix)]
#[test]
fn output_held_open_past_the_deadline_is_timeout() {
    let short = Policy {
        timeout: Duration::from_millis(300),
        ..policy()
    };
    let start = Instant::now();
    let failure = run("/bin/sh", &["-c", "printf hello; sleep 3 &"], &short).unwrap_err();
    assert_eq!(failure.code, TIMEOUT);
    // The call ends near the 300 ms deadline, not at the grandchild's end of
    // file after its 3 s sleep; the bound leaves room for a loaded machine.
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[cfg(windows)]
#[test]
fn captures_streams_status_windows() {
    let ok = run("cmd.exe", &["/c", "cmd.exe /c exit 7"], &policy()).unwrap();
    assert_eq!(ok.return_code, 7);
}

#[cfg(unix)]
fn is_running(target: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", "--", target])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether `target` ended, a moment after the call that ends it returned. What is
/// left is ended here: a failed assertion leaves no process behind.
#[cfg(unix)]
fn ended(target: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while is_running(target) {
        if Instant::now() > deadline {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", "--", target])
                .status();
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// A program that never stops writing ends at the ceiling, with its tree, not at
/// the timeout (`host-exec.md`, "Limits").
#[cfg(unix)]
#[test]
fn a_stream_past_its_ceiling_ends_the_tree_at_once() {
    let long = Policy {
        timeout: Duration::from_secs(30),
        ..policy()
    };
    let noted = std::env::temp_dir().join(format!("bn-exec-ceiling-{}", std::process::id()));
    let path = noted.to_str().expect("UTF-8 path");
    for writer in ["exec yes", "exec yes >&2", "yes & exit 0"] {
        let script = format!("sleep 40 >/dev/null 2>&1 & echo $! > \"$1\"; {writer}");
        let start = Instant::now();
        let failure = run("/bin/sh", &["-c", &script, "sh", path], &long).unwrap_err();
        assert_eq!(failure.code, CAPTURE_LIMIT, "{writer}: {}", failure.cause());
        assert!(start.elapsed() < Duration::from_secs(20), "{writer}");
        let sleeper = std::fs::read_to_string(&noted).expect("the pid");
        assert!(ended(sleeper.trim()), "{writer}: the tree went on");
    }
    std::fs::remove_file(noted).expect("remove the file");
}

/// A process that the tree is creating when it ends does not get the signal to the
/// group on macOS; it must end all the same.
#[cfg(unix)]
#[test]
fn a_process_created_while_the_tree_ends_is_ended_too() {
    const SCRIPT: &str =
        "echo $$ > \"$1\"; i=0; while [ $i -lt 40 ]; do sleep 40 & i=$((i+1)); done; wait";
    let noted = std::env::temp_dir().join(format!("bn-exec-forking-{}", std::process::id()));
    let path = noted.to_str().expect("UTF-8 path");
    let (mut covered, mut left) = (0, Vec::new());
    for round in 0..90 {
        let _ = std::fs::remove_file(&noted);
        let short = Policy {
            timeout: Duration::from_millis(5 + round % 30),
            ..policy()
        };
        let failure = run("/bin/sh", &["-c", SCRIPT, "sh", path], &short).unwrap_err();
        assert_eq!(failure.code, TIMEOUT);
        // The shell may end before it writes.
        let Some(group) = std::fs::read_to_string(&noted)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        else {
            continue;
        };
        covered += 1;
        if !ended(&format!("-{group}")) {
            left.push(group);
        }
    }
    let _ = std::fs::remove_file(noted);
    assert!(covered > 10, "only {covered} shells started");
    assert!(left.is_empty(), "{} of {covered} trees went on", left.len());
}
