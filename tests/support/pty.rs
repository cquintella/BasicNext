// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A pseudo-terminal for a test, and the mode it is in.

#![allow(
    dead_code,
    unsafe_code,
    reason = "POSIX terminal calls; each test target uses some of them"
)]

use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::sync::{Mutex, PoisonError};

/// The master and the slave of a new terminal, in canonical mode with echo.
///
/// One at a time: `ptsname` answers in a buffer that every thread shares, so
/// without the lock a test may open the terminal of another test, and lose it when
/// that one ends. Every terminal of a test target is opened here for that reason.
pub fn open_pair() -> (File, File) {
    static OPENING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = OPENING.lock().unwrap_or_else(PoisonError::into_inner);
    // A program under test that held the master too would not see its terminal go
    // away when the test ends, and would stay behind.
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: takes plain flags and returns a new descriptor or -1.
    let descriptor = unsafe { libc::posix_openpt(flags) };
    assert!(
        descriptor >= 0,
        "posix_openpt: {}",
        io::Error::last_os_error()
    );
    // SAFETY: a new descriptor that nothing else owns.
    let master = unsafe { File::from_raw_fd(descriptor) };
    // SAFETY: `master` is an open terminal master.
    let granted = unsafe { libc::grantpt(master.as_raw_fd()) };
    assert_eq!(granted, 0, "grantpt: {}", io::Error::last_os_error());
    // SAFETY: `master` is an open terminal master.
    let unlocked = unsafe { libc::unlockpt(master.as_raw_fd()) };
    assert_eq!(unlocked, 0, "unlockpt: {}", io::Error::last_os_error());
    let slave = File::options()
        .read(true)
        .write(true)
        .open(OsStr::from_bytes(&slave_name(&master)))
        .expect("open the terminal slave");
    (master, slave)
}

fn slave_name(master: &File) -> Vec<u8> {
    // SAFETY: `master` is an open terminal master.
    let name = unsafe { libc::ptsname(master.as_raw_fd()) };
    assert!(!name.is_null(), "ptsname: {}", io::Error::last_os_error());
    // SAFETY: not null and NUL-terminated; no other thread calls `ptsname`
    // meanwhile, because `open_pair` holds its lock.
    unsafe { CStr::from_ptr(name) }.to_bytes().to_vec()
}

/// The local mode flags of the terminal.
pub fn local_flags(slave: &File) -> libc::tcflag_t {
    let mut mode = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: an open descriptor and a place for the answer.
    let read = unsafe { libc::tcgetattr(slave.as_raw_fd(), mode.as_mut_ptr()) };
    assert_eq!(read, 0, "tcgetattr: {}", io::Error::last_os_error());
    // SAFETY: `tcgetattr` succeeded, so it filled the answer.
    unsafe { mode.assume_init() }.c_lflag
}

pub fn is_canonical_with_echo(slave: &File) -> bool {
    let both = libc::ICANON | libc::ECHO;
    local_flags(slave) & both == both
}
