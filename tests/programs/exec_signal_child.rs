// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A signal that ends a program also ends the process its `HOST.Exec.Run`
//! is waiting for, on both backends: a terminal Ctrl-C (SIGINT to the job's
//! process group) and a SIGTERM, SIGHUP or SIGQUIT to the program alone. The child
//! leads its own process group (so a timeout can end its whole tree), which
//! keeps the terminal's signals from reaching it directly. Unix only.

#![cfg(unix)]

use super::pty;
use super::support::{TestDir, bnc, bni, compile_native, workspace_root};
use std::fs;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PROGRAM: &str = "tests/host/exec_signal_child.bn";
/// How long the child may take to start and write its pid.
const START_GRACE: Duration = Duration::from_secs(10);
/// How long the program and its child may take to end after the signal.
const END_GRACE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);

/// How the signal reaches the program.
#[derive(Clone, Copy, Debug)]
enum Delivery {
    /// A terminal Ctrl-C: SIGINT to the job's process group.
    TerminalInterrupt,
    /// SIGTERM to the program's pid only.
    Terminate,
    /// SIGHUP to the program's pid only (a closed terminal).
    HangUp,
    /// SIGQUIT to the program's pid only (Ctrl-\ in a terminal).
    Quit,
}

fn kill(arguments: &[&str]) {
    let status = Command::new("kill")
        .args(arguments)
        .stderr(Stdio::null())
        .status()
        .expect("run kill");
    assert!(status.success(), "kill {arguments:?}");
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn wait_for(mut condition: impl FnMut() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(POLL);
    }
    condition()
}

fn check(mut command: Command, delivery: Delivery, pid_file: &Path, label: &str) {
    // The program leads its own group and starts with the default
    // disposition of the ending signals, as a job of an interactive shell
    // does; a battery run as a background job would pass SIGINT ignored.
    #[allow(unsafe_code, reason = "reset signal dispositions in the child")]
    // SAFETY: between fork and exec the hook only calls `signal`, which is
    // async-signal-safe, and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            reset_ending_signals();
            Ok(())
        });
    }
    let mut program = command
        .arg(pid_file)
        .process_group(0)
        .stdout(Stdio::null())
        .spawn()
        .expect("start the program");
    assert!(
        wait_for(
            || fs::read_to_string(pid_file).is_ok_and(|text| text.ends_with('\n')),
            START_GRACE
        ),
        "{label}: the child never started"
    );
    let child = fs::read_to_string(pid_file).expect("pid").trim().to_owned();
    let program_pid = program.id().to_string();
    match delivery {
        Delivery::TerminalInterrupt => kill(&["-INT", "--", &format!("-{program_pid}")]),
        Delivery::Terminate => kill(&["-TERM", &program_pid]),
        Delivery::HangUp => kill(&["-HUP", &program_pid]),
        Delivery::Quit => kill(&["-QUIT", &program_pid]),
    }
    let ended = wait_for(
        || program.try_wait().is_ok_and(|status| status.is_some()),
        END_GRACE,
    );
    let child_gone = wait_for(|| !alive(&child), END_GRACE);
    if !child_gone {
        // Leave no 50-second sleeper behind a failed assertion.
        let _ = Command::new("kill").args(["-KILL", &child]).status();
    }
    if !ended {
        let _ = program.kill();
    }
    let status = program.wait().expect("the program's status");
    assert!(ended, "{label}: {delivery:?} did not end the program");
    assert!(child_gone, "{label}: {delivery:?} left the child running");
    // The handler ends the groups and raises the signal again with its
    // default action, so the program dies of that signal, not of an exit.
    assert_eq!(
        status.signal(),
        Some(delivery.signal()),
        "{label}: {delivery:?} must end the program by the signal itself"
    );
}

impl Delivery {
    fn signal(self) -> i32 {
        match self {
            Self::TerminalInterrupt => libc::SIGINT,
            Self::Terminate => libc::SIGTERM,
            Self::HangUp => libc::SIGHUP,
            Self::Quit => libc::SIGQUIT,
        }
    }
}

const DELIVERIES: [Delivery; 4] = [
    Delivery::TerminalInterrupt,
    Delivery::Terminate,
    Delivery::HangUp,
    Delivery::Quit,
];

#[test]
fn a_signal_that_ends_the_interpreter_ends_its_exec_child() {
    let source = workspace_root().join(PROGRAM);
    for delivery in DELIVERIES {
        let directory = TestDir::new("exec-signal-bni").expect("directory");
        let mut command = bni();
        command.arg("run").arg(&source).arg("--");
        check(command, delivery, &directory.join("child.pid"), "bni");
    }
}

#[test]
fn a_signal_that_ends_a_compiled_program_ends_its_exec_child() {
    let source = workspace_root().join(PROGRAM);
    let build = TestDir::new("exec-signal-bnc").expect("directory");
    let artifact = compile_native(&source, &build);
    for delivery in DELIVERIES {
        let directory = TestDir::new("exec-signal-run").expect("directory");
        check(
            Command::new(&artifact),
            delivery,
            &directory.join("child.pid"),
            "bnc",
        );
    }
}

/// Gives the ending signals their default disposition (run in the child,
/// between fork and exec).
#[allow(unsafe_code, reason = "reset signal dispositions in the child")]
fn reset_ending_signals() {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: `signal` is async-signal-safe and touches no memory of ours.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
}

/// Starts a child that writes its pid to `HOST.Args[1]`, and uses the keyboard
/// before it or, as `HOST.Args[2]` says, after it.
const WITH_KEYBOARD: &str = r#"IMPORT HOST.Exec AS Exec
IMPORT HOST.FileSystem AS FS
IMPORT HOST.Keyboard AS Keyboard

FUNCTION Work(path AS STRING) AS INTEGER OR Error
    LET args AS STRING[2]
    args[0] = "-c"
    args[1] = "echo $$ > '" + path + "'; exec sleep 50"
    LET result AS Exec.Result OR Error = Exec.Run("/bin/sh", args)
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    IF HOST.Args[2] = "keyboard" THEN
        LET first AS BOOLEAN OR Error = Keyboard.KeyAvailable()
    END IF
    LET work AS Task OR Error = ASYNC(Work, HOST.Args[1])
    LET waiting AS BOOLEAN = TRUE
    WHILE waiting
        LET found AS BOOLEAN OR Error = FS.Exists(HOST.Args[1])
        IF found IS BOOLEAN THEN
            waiting = NOT found
        END IF
    END WHILE
    LET later AS BOOLEAN OR Error = Keyboard.KeyAvailable()
    IF work IS Task THEN
        LET done AS INTEGER OR Error = AWAIT(work, 30000)
    END IF
END FUNCTION
"#;

/// The keyboard and `HOST.Exec` both act on an ending signal: whichever was used
/// first, the child ends and the terminal is given back.
#[test]
fn a_signal_restores_the_terminal_and_ends_the_exec_child() {
    let directory = TestDir::new("exec-signal-keyboard").expect("directory");
    let source = directory.join("main.bn");
    fs::write(&source, WITH_KEYBOARD).expect("source");
    let artifact = compile_native(&source, &directory);
    let dynamic = directory.join("dynamic");
    let built = bnc()
        .arg("--dynamic-libraries")
        .arg(&source)
        .arg("-o")
        .arg(&dynamic)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "{built:?}");
    let pid_file = directory.join("child.pid");
    for first in ["keyboard", "exec"] {
        for signal in [libc::SIGTERM, libc::SIGQUIT] {
            let mut interpreted = bni();
            interpreted.arg("run").arg(&source).arg("--");
            for mut command in [interpreted, Command::new(&artifact), Command::new(&dynamic)] {
                let _ = fs::remove_file(&pid_file);
                let (_master, slave) = pty::open_pair();
                #[allow(unsafe_code, reason = "reset signal dispositions in the child")]
                // SAFETY: as in `check`.
                unsafe {
                    command.pre_exec(|| {
                        reset_ending_signals();
                        Ok(())
                    });
                }
                let mut program = command
                    .arg(&pid_file)
                    .arg(first)
                    .stdin(Stdio::from(slave.try_clone().expect("terminal")))
                    .stdout(Stdio::null())
                    .spawn()
                    .expect("start the program");
                let started = wait_for(
                    || {
                        fs::read_to_string(&pid_file).is_ok_and(|text| text.ends_with('\n'))
                            && !pty::is_canonical_with_echo(&slave)
                    },
                    START_GRACE,
                );
                kill(&[&format!("-{signal}"), &program.id().to_string()]);
                let status = program.wait().expect("the program's status");
                let child = fs::read_to_string(&pid_file).unwrap_or_default();
                let child = child.trim();
                let child_gone = wait_for(|| !alive(child), END_GRACE);
                if !child_gone {
                    let _ = Command::new("kill").args(["-KILL", child]).status();
                }
                let label = format!("{first} first, signal {signal}, {command:?}");
                assert!(started, "{label}: the child or the keyboard never started");
                assert_eq!(status.signal(), Some(signal), "{label}");
                assert!(child_gone, "{label}: the child went on");
                assert!(
                    pty::is_canonical_with_echo(&slave),
                    "{label}: the terminal was not restored"
                );
            }
        }
    }
}
