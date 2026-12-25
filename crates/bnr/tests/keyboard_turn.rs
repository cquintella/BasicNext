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
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    for turn in turns {
        std::thread::sleep(Duration::from_millis(300));
        master.write_all(turn).expect("write a turn");
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().expect("poll bnr").is_none() {
        assert!(Instant::now() < deadline, "bnr did not quit");
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("bnr stdout")
        .read_to_string(&mut stdout)
        .expect("read bnr stdout");
    assert!(
        stdout.contains("TRUE"),
        "the turn never entered keyboard mode: {stdout:?}"
    );
    assert!(
        pty::is_canonical_with_echo(&slave),
        "a bnr turn left the terminal in keyboard mode"
    );
}
