// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The terminal the keyboard tests use stays theirs while other tests open and
//! close terminals of their own.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    unsafe_code,
    unreachable_pub,
    reason = "integration test: terminal size through libc"
)]

#[path = "support/pty.rs"]
mod pty;

use std::fs::File;
use std::io;
use std::os::unix::io::AsRawFd;
use std::process::{Command, Stdio};

const THREADS: u16 = 8;
const TERMINALS: u16 = 200;

fn set_size(terminal: &File, rows: u16, columns: u16) {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: an open terminal and an initialized size.
    let set = unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
    assert_eq!(set, 0, "TIOCSWINSZ: {}", io::Error::last_os_error());
}

fn size(terminal: &File) -> (u16, u16) {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: an open terminal and a place for the answer.
    let read = unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCGWINSZ, &raw mut size) };
    assert_eq!(read, 0, "TIOCGWINSZ: {}", io::Error::last_os_error());
    (size.ws_row, size.ws_col)
}

/// A size set on the master is read on the slave only when both are the same
/// terminal.
#[test]
fn a_terminal_stays_readable_after_its_child_ends() {
    std::thread::scope(|scope| {
        for row in 1..=THREADS {
            scope.spawn(move || {
                for column in 1..=TERMINALS {
                    let (master, slave) = pty::open_pair();
                    set_size(&master, row, column);
                    assert_eq!(size(&slave), (row, column), "the slave of another terminal");
                    // One child in 8 terminals: 200 in all.
                    if column % THREADS == 0 {
                        let status = Command::new("/bin/echo")
                            .stdin(Stdio::from(slave.try_clone().expect("clone the slave")))
                            .stdout(Stdio::null())
                            .status()
                            .expect("run a child on the terminal");
                        assert!(status.success());
                    }
                    assert!(pty::is_canonical_with_echo(&slave));
                }
            });
        }
    });
}
