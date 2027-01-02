// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The exit status of `bni`, `bnc` and `bnr` does not depend on whether anyone
//! reads their diagnostics, and a tool that cannot write its own output fails
//! without a panic.

use super::support::{TestDir, bnc, bni, bnr};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

const LIMIT: Duration = Duration::from_secs(60);
const WARNS: &str = "//use_version=0.6.0\nFUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n";
const FAILS: &str = "FUNCTION Start() AS VOID\n    PRINT missing\nEND FUNCTION\n";
const STOPS: &str = "FUNCTION Start() AS VOID\n    LET v AS INTEGER[1] = [1]\n    LET i AS INTEGER = 1\n    PRINT v[i]\nEND FUNCTION\n";

/// Which stream of the tool has lost its reader.
#[derive(Clone, Copy, PartialEq)]
enum Lost {
    Nothing,
    Errors,
    Output,
}

/// The exit status of `command`. The lost stream is a pipe whose reader is
/// closed before the tool starts.
fn status(mut command: Command, input: Option<&str>, lost: Lost) -> i32 {
    let closed = || {
        let (reader, writer) = std::io::pipe().expect("pipe");
        drop(reader);
        Stdio::from(writer)
    };
    command
        .stdin(Stdio::piped())
        .stdout(if lost == Lost::Output {
            closed()
        } else {
            Stdio::null()
        })
        .stderr(if lost == Lost::Errors {
            closed()
        } else {
            Stdio::null()
        });
    let mut child = command.spawn().expect("start the tool");
    drop(command);
    let mut stdin = child.stdin.take().expect("piped");
    // The tool may end before it reads its input.
    let _ = stdin.write_all(input.unwrap_or_default().as_bytes());
    drop(stdin);
    let ended = child.wait_timeout(LIMIT).expect("wait");
    if ended.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    ended
        .and_then(|status| status.code())
        .expect("the tool ends by itself")
}

#[test]
fn closed_diagnostics_keep_the_exit_status() {
    let directory = TestDir::new("closed-diagnostics").expect("directory");
    let program = |name: &str, text: &str| {
        let path = directory.join(name);
        std::fs::write(&path, text).expect("write the program");
        path
    };
    let warns = program("warns.bn", WARNS);
    let fails = program("fails.bn", FAILS);
    let stops = program("stops.bn", STOPS);
    let absent = directory.join("absent.bn");
    for (path, expected) in [
        (&warns, [0, 0, 0]),
        (&fails, [1, 1, 1]),
        (&stops, [1, 0, 0]),
        (&absent, [2, 2, 2]),
    ] {
        for lost in [Lost::Nothing, Lost::Errors] {
            let mut interpret = bni();
            interpret.arg("run").arg(path);
            let mut check = bni();
            check.arg("check").arg(path);
            let mut compile = bnc();
            compile.arg(path).arg("-o").arg(directory.join("out"));
            let found = [interpret, check, compile].map(|command| status(command, None, lost));
            assert_eq!(found, expected, "{} (run, check, bnc)", path.display());
        }
    }
    // An option that does not exist prints the help on standard error.
    for lost in [Lost::Nothing, Lost::Errors] {
        for mut command in [bni(), bnc(), bnr()] {
            command.arg("--no-such-option");
            assert_eq!(status(command, None, lost), 2);
        }
    }
}

#[test]
fn closed_diagnostics_keep_the_exit_status_of_a_session() {
    for lost in [Lost::Nothing, Lost::Errors] {
        assert_eq!(status(bnr(), Some("PRINT missing\n"), lost), 2);
        assert_eq!(status(bnr(), Some("PRINT 1\n"), lost), 0);
    }
}

#[test]
fn closed_output_of_a_tool_is_a_failure_of_the_tool() {
    for mut command in [bni(), bnc(), bnr()] {
        command.arg("--help");
        assert_eq!(status(command, None, Lost::Output), 2);
    }
    #[cfg(unix)]
    for command in [bni(), bnc(), bnr()] {
        // The descriptor itself is closed: no pipe, no null device.
        let mut shell = Command::new("/bin/sh");
        shell
            .args(["-c", "exec \"$0\" --version >&-"])
            .arg(command.get_program());
        assert_eq!(status(shell, None, Lost::Nothing), 2, "{command:?}");
    }
    #[cfg(unix)]
    {
        let mut shell = Command::new("/bin/sh");
        shell
            .args(["-c", "exec \"$0\" eval --session --format json >&-"])
            .arg(bni().get_program());
        let quit = "{\"action\":\"quit\"}\n";
        assert_eq!(status(shell, Some(quit), Lost::Nothing), 2, "session");
    }
    for turn in ["PRINT 1\n", "1+1\n", ":help\n"] {
        assert_eq!(status(bnr(), Some(turn), Lost::Output), 2, "{turn}");
    }
}
