// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Whether a standard stream could be written when the process started.

use std::io;

/// Refuses the stream `descriptor` when nobody could write to it at the start of
/// the process. The Rust library drops the text of such a stream, and the number
/// of a closed one may name another file by now, or the null device the Rust
/// runtime opens there.
///
/// # Errors
///
/// `EBADF`.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub fn check_open(descriptor: i32) -> io::Result<()> {
    if unwritable_at_start::contains(descriptor) {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    Ok(())
}

/// The other systems start a program with every standard stream it was given.
///
/// # Errors
///
/// Never.
#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
pub fn check_open(_descriptor: i32) -> io::Result<()> {
    Ok(())
}

/// Which standard streams were closed, or open for reading only, when the
/// process started. It is read
/// before `main`, because the runtime of a Rust program opens the null device in
/// their place.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[allow(unsafe_code)] // A function the loader calls, and fcntl, have no safe API.
mod unwritable_at_start {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// One bit for each descriptor.
    static UNWRITABLE: AtomicI32 = AtomicI32::new(0);

    pub(super) fn contains(descriptor: i32) -> bool {
        UNWRITABLE.load(Ordering::Relaxed) & (1 << descriptor) != 0
    }

    extern "C" fn note() {
        for descriptor in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            // SAFETY: `fcntl` with F_GETFL takes integers and touches no memory.
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags == -1 || flags & libc::O_ACCMODE == libc::O_RDONLY {
                UNWRITABLE.fetch_or(1 << descriptor, Ordering::Relaxed);
            }
        }
    }

    // SAFETY: the section holds pointers to C functions the loader calls once,
    // before `main`; `note` allocates nothing and uses only system calls and an
    // atomic, so it needs no part of the Rust runtime.
    #[used]
    #[cfg_attr(
        target_vendor = "apple",
        unsafe(link_section = "__DATA,__mod_init_func")
    )]
    #[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
    static NOTE: extern "C" fn() = note;
}

/// The other systems start a program with every standard stream it was given.
#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
mod unwritable_at_start {
    pub(super) fn contains(_descriptor: i32) -> bool {
        false
    }
}
