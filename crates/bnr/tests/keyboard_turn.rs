// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bnr` leaves the terminal as it found it after a session whose turn used
//! `HOST.Keyboard`. Between turns the line editor holds the terminal in its
//! own raw mode while it reads, so the terminal mode cannot show from outside
//! whether the turn-end restore ran; this test checks the session end.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test"
)]

#[path = "../../../tests/support/pty.rs"]
mod pty;

use std::io::{Read, Write};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What the line editor writes each time it begins to read a line, once the
/// terminal is in its raw mode.
const READS_A_LINE: &str = "\x1b[?2004h";
/// How long `bnr` may take to read the next line, or to quit.
const TURN_WAIT: Duration = Duration::from_secs(20);

/// Reads `stdout` to its end on a thread, which returns the text, and sends one
/// message for each line `bnr` begins to read.
fn lines_asked(mut stdout: ChildStdout) -> (Receiver<()>, JoinHandle<String>) {
    let (asked, asks) = channel();
    let reader = std::thread::spawn(move || {
        let (mut text, mut told) = (Vec::new(), 0);
        let mut bytes = [0; 1024];
        loop {
            let count = stdout.read(&mut bytes).expect("read bnr stdout");
            if count == 0 {
                return String::from_utf8(text).expect("text");
            }
            text.extend_from_slice(&bytes[..count]);
            let marks = text
                .windows(READS_A_LINE.len())
                .filter(|window| *window == READS_A_LINE.as_bytes())
                .count();
            while told < marks {
                told += 1;
                if asked.send(()).is_err() {
                    // Every turn is typed, or the test failed: nobody listens.
                    break;
                }
            }
        }
    });
    (asks, reader)
}

#[test]
fn restore_after_stop_trap_and_bnr_turn_bnr() {
    let (mut master, slave) = pty::open_pair();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bnr"))
        .env_remove("BN_KEYBOARD_KITTY")
        .stdin(Stdio::from(slave.try_clone().expect("clone PTY slave")))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn bnr");
    let turns: [&[u8]; 4] = [
        b"IMPORT HOST.Keyboard AS KB\r",
        b"LET available AS BOOLEAN OR Error = KB.KeyAvailable()\r",
        b"PRINT available IS BOOLEAN\r",
        b":quit\r",
    ];
    // A turn typed before `bnr` reads is echoed by the terminal, and `bnr` then
    // waits for a reader of that echo to change the mode: this test is none.
    let (asks, reader) = lines_asked(child.stdout.take().expect("bnr stdout"));
    for turn in turns {
        asks.recv_timeout(TURN_WAIT).expect("bnr reads a line");
        master.write_all(turn).expect("write a turn");
    }
    let deadline = Instant::now() + TURN_WAIT;
    while child.try_wait().expect("poll bnr").is_none() {
        assert!(Instant::now() < deadline, "bnr did not quit");
        std::thread::sleep(Duration::from_millis(50));
    }
    let stdout = reader.join().expect("the reader of stdout");
    assert!(
        stdout.contains("TRUE"),
        "the turn never entered keyboard mode: {stdout:?}"
    );
    assert!(
        pty::is_canonical_with_echo(&slave),
        "a bnr turn left the terminal in keyboard mode"
    );
}
