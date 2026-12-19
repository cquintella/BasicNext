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
    unsafe_code,
    reason = "integration test: PTY setup through libc"
)]

use std::ffi::CStr;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Opens a PTY pair in canonical mode with echo.
fn open_pty_pair() -> (fs::File, fs::File) {
    // SAFETY: `posix_openpt` returns a new PTY master fd or -1.
    let master_fd = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    assert!(master_fd >= 0, "posix_openpt failed");
    // SAFETY: newly created owned fd.
    let master = unsafe { fs::File::from_raw_fd(master_fd) };
    // SAFETY: valid PTY master fd.
    let granted = unsafe { libc::grantpt(master.as_raw_fd()) };
    assert_eq!(granted, 0, "grantpt failed");
    // SAFETY: valid PTY master fd.
    let unlocked = unsafe { libc::unlockpt(master.as_raw_fd()) };
    assert_eq!(unlocked, 0, "unlockpt failed");
    // SAFETY: valid PTY master fd; the returned pointer is read at once.
    let name = unsafe { libc::ptsname(master.as_raw_fd()) };
    assert!(!name.is_null(), "ptsname failed");
    // SAFETY: `ptsname` returned a NUL-terminated string.
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(
        unsafe { CStr::from_ptr(name) }.to_bytes(),
    ))
    .to_path_buf();
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("open PTY slave");
    (master, slave)
}

fn is_canonical_with_echo(slave: &fs::File) -> bool {
    // SAFETY: zeroed termios is a valid out-parameter.
    let mut mode: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd and termios pointer.
    let read = unsafe { libc::tcgetattr(slave.as_raw_fd(), &raw mut mode) };
    read == 0 && mode.c_lflag & libc::ICANON != 0 && mode.c_lflag & libc::ECHO != 0
}

#[test]
fn restore_after_stop_trap_and_bnr_turn_bnr() {
    let (mut master, slave) = open_pty_pair();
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
        is_canonical_with_echo(&slave),
        "a bnr turn left the terminal in keyboard mode"
    );
}
