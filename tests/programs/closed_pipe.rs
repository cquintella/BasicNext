// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A reader that leaves a pipe, on both backends. The program that writes to
//! it reads an `Error`: a compiled program once died of `SIGPIPE`, so a client
//! that left could stop a server. A program whose own standard output lost its
//! reader still ends. Unix only.

#![cfg(unix)]

use super::support::{TestDir, bni, compile_native, run, workspace_root};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use wait_timeout::ChildExt;

const WRITER: &str = "tests/host/pipe_reader_leaves.bn";
const PRINTER: &str = "tests/host/print_without_end.bn";
const LIMIT: Duration = Duration::from_secs(20);

fn interpreted(program: &str) -> Command {
    let mut command = bni();
    command
        .arg("run")
        .arg(workspace_root().join(program))
        .arg("--");
    command
}

fn compiled(program: &str, directory: &TestDir) -> Command {
    Command::new(compile_native(workspace_root().join(program), directory))
}

/// Runs `command` on a pipe whose reader takes four bytes and leaves.
fn reads_an_error(mut command: Command, directory: &TestDir) {
    let pipe = directory.join("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status().expect("mkfifo");
    assert!(made.success(), "mkfifo: {made}");
    let reader = thread::spawn({
        let pipe = pipe.clone();
        move || leave_after_four_bytes(&pipe)
    });
    let mut output = run(command.arg(&pipe), None, LIMIT).expect("run the program");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "the write failed\n",
        "{}",
        output.status
    );
    assert!(output.status.success(), "{}", output.status);
    output.accept_expected_status();
    reader.join().expect("the reader");
}

fn leave_after_four_bytes(pipe: &Path) {
    let mut taken = [0; 4];
    std::fs::File::open(pipe)
        .and_then(|mut file| file.read_exact(&mut taken))
        .expect("read four bytes");
}

/// Runs `command`, which prints without end, and leaves after one line.
fn ends(mut command: Command) {
    let mut program = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the program");
    let mut line = String::new();
    BufReader::new(program.stdout.take().expect("piped"))
        .read_line(&mut line)
        .expect("one line");
    assert_eq!(line, "line\n", "the first line it prints");
    let status = program.wait_timeout(LIMIT).expect("wait");
    if status.is_none() {
        let _ = program.kill();
        let _ = program.wait();
    }
    assert!(
        status.is_some_and(|status| !status.success()),
        "a program nobody reads must end: {status:?}"
    );
}

#[test]
fn a_write_to_a_pipe_without_reader_is_an_error_under_bni() {
    let directory = TestDir::new("closed-pipe-bni").expect("directory");
    reads_an_error(interpreted(WRITER), &directory);
}

#[test]
fn a_write_to_a_pipe_without_reader_is_an_error_under_bnc() {
    let directory = TestDir::new("closed-pipe-bnc").expect("directory");
    reads_an_error(compiled(WRITER, &directory), &directory);
}

#[test]
fn a_program_whose_output_nobody_reads_ends_on_both_backends() {
    let directory = TestDir::new("closed-output").expect("directory");
    ends(interpreted(PRINTER));
    ends(compiled(PRINTER, &directory));
}
