// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Async-signal-safe restoration of the terminal while `HOST.Keyboard` holds it
//! in keyboard mode: termination signals restore it before their default
//! action, and `SIGTSTP` restores it, stops, and re-applies it on `SIGCONT`.
//! Also `SIGPIPE`, which a compiled program ignores as `bni` does.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicUsize, Ordering};

use super::{KITTY_POP_EVENTS, KITTY_PUSH_EVENTS};

/// No terminal mode is saved.
const INACTIVE: u8 = 0;
/// `publish` is writing the saved modes.
const PUBLISHING: u8 = 1;
/// Keyboard mode is on and the saved modes are valid.
const ACTIVE: u8 = 2;
/// A termination handler restored the terminal; the process is ending. Final.
const TERMINATING: u8 = 3;
/// The stop handler restored the terminal and is stopping the process.
const SUSPENDED: u8 = 4;
/// The runtime is restoring the terminal outside a signal handler.
const RESTORING: u8 = 5;
/// The stop handler is re-applying keyboard mode after `SIGCONT`.
const RESUMING: u8 = 6;

static STATE: AtomicU8 = AtomicU8::new(INACTIVE);
static KITTY_ACTIVE: AtomicBool = AtomicBool::new(false);
static INSTALLED: Once = Once::new();
/// Odd from just before a stop until keyboard mode is back and the input typed
/// while stopped is discarded; it changes on each half. The drain reads nothing
/// while it is odd and drops a read during which it changed, so that input never
/// reaches the decoder from any thread.
static INPUT_EPOCH: AtomicUsize = AtomicUsize::new(0);
/// A termination signal that arrived while a stop handler held the terminal
/// (`SUSPENDED` or `RESUMING`), or 0. That handler is the last to touch the
/// terminal, so it restores it and raises this signal itself.
static DEFERRED_TERMINATION: AtomicI32 = AtomicI32::new(0);

/// The terminal mode found at entry and the keyboard mode applied over it.
#[derive(Clone, Copy)]
struct Modes {
    original: libc::termios,
    keyboard: libc::termios,
}

struct SavedModes(UnsafeCell<MaybeUninit<Modes>>);

// SAFETY: `SavedModes` is written only by `publish`, after the atomic
// `INACTIVE -> PUBLISHING` transition, and published by a `Release` store of
// `ACTIVE`. Signal handlers read it only after an `Acquire` transition out of
// `ACTIVE`, `SUSPENDED`, `RESTORING` or `RESUMING`. The state returns to
// `INACTIVE` only from `RESTORING`, which `begin_restore` enters from
// `ACTIVE` alone and never while a stop handler holds `SUSPENDED` or
// `RESUMING`; `TERMINATING` is final. So no write overlaps a handler's read.
unsafe impl Sync for SavedModes {}

static SAVED: SavedModes = SavedModes(UnsafeCell::new(MaybeUninit::uninit()));

/// Signals whose default action ends the process; their handler restores first.
const TERMINATION_SIGNALS: [libc::c_int; 4] =
    [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// This program set `SIGPIPE` aside itself: its parent did not ask for that.
static BROKEN_PIPE_SET_ASIDE: AtomicBool = AtomicBool::new(false);

/// Ignores `SIGPIPE`, so a write to a pipe or a socket whose other end left is
/// an error its caller receives, not the silent end of the program. The main
/// of a Rust program does this; the main `bnc` emits is not one. A disposition
/// inherited from the parent other than the default stays.
pub(super) fn ignore_broken_pipe() {
    // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action only reads the disposition into the local.
    let read = unsafe { libc::sigaction(libc::SIGPIPE, std::ptr::null(), &raw mut current) };
    if read == 0 && current.sa_sigaction == libc::SIG_DFL {
        set_disposition(libc::SIGPIPE, libc::SIG_IGN);
        BROKEN_PIPE_SET_ASIDE.store(true, Ordering::Release);
    }
}

/// Ends the program by `SIGPIPE` if [`ignore_broken_pipe`] set it aside.
pub(super) fn end_by_broken_pipe() {
    if BROKEN_PIPE_SET_ASIDE.load(Ordering::Acquire) {
        raise_default(libc::SIGPIPE);
    }
}

/// Moves `STATE` to `to` from whichever state of `from` it holds; `None` when
/// it holds none, else the state it left. One read, then a compare-exchange on
/// that value, retried if another thread moved the state in between, so a
/// state of `from` is never missed while the state changes under the call.
fn transition_from(from: &[u8], to: u8) -> Option<u8> {
    let mut current = STATE.load(Ordering::Acquire);
    loop {
        if !from.contains(&current) {
            return None;
        }
        match STATE.compare_exchange(current, to, Ordering::AcqRel, Ordering::Acquire) {
            Ok(left) => return Some(left),
            Err(now) => current = now,
        }
    }
}

/// Moves `STATE` to `to` from any state of `from`.
fn transition(from: &[u8], to: u8) -> bool {
    transition_from(from, to).is_some()
}

/// The calling thread's `errno` (async-signal-safe), so a handler that returns
/// to the interrupted code can give it back unchanged.
fn errno_location() -> *mut libc::c_int {
    #[cfg(any(target_os = "linux", target_os = "redox"))]
    // SAFETY: returns the calling thread's errno slot; no other effect.
    let location = unsafe { libc::__errno_location() };
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly"
    ))]
    // SAFETY: returns the calling thread's errno slot; no other effect.
    let location = unsafe { libc::__error() };
    #[cfg(any(target_os = "android", target_os = "netbsd", target_os = "openbsd"))]
    // SAFETY: returns the calling thread's errno slot; no other effect.
    let location = unsafe { libc::__errno() };
    location
}

/// Saves `errno` on creation and puts it back when dropped.
struct SavedErrno(libc::c_int);

impl SavedErrno {
    fn new() -> Self {
        // SAFETY: the calling thread's errno slot is valid for the thread's life.
        Self(unsafe { *errno_location() })
    }
}

impl Drop for SavedErrno {
    fn drop(&mut self) {
        // SAFETY: as in `new`.
        unsafe { *errno_location() = self.0 };
    }
}

/// Resets `sig` to its default action, unblocks it and raises it, so the
/// default action happens now (async-signal-safe).
fn raise_default(sig: libc::c_int) {
    set_default(sig);
    set_blocked(sig, libc::SIG_UNBLOCK);
    // SAFETY: `raise` is async-signal-safe; `sig` now has its default action.
    let _ = unsafe { libc::raise(sig) };
}

/// The saved modes. Callers hold a state in which `SAVED` is initialized.
fn saved_modes() -> Modes {
    // SAFETY: see `SavedModes`: the caller's transition guarantees `SAVED`
    // was initialized by `publish` and is not being written.
    let saved = unsafe { &*SAVED.0.get() };
    // SAFETY: as above, `publish` initialized the value before `ACTIVE`.
    unsafe { saved.assume_init_read() }
}

/// Writes static bytes to standard output (async-signal-safe).
fn write_stdout(bytes: &[u8]) {
    // SAFETY: `write(2)` is async-signal-safe; `bytes` is a valid static slice.
    let _ = unsafe { libc::write(libc::STDOUT_FILENO, bytes.as_ptr().cast(), bytes.len()) };
}

/// Applies `mode` to standard input (async-signal-safe).
fn apply(mode: &libc::termios) {
    // SAFETY: `tcsetattr` is async-signal-safe; `mode` is a valid `termios`.
    let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, mode) };
}

/// Leaves keyboard mode from a signal handler: Kitty first, then termios.
fn leave(modes: &Modes, kitty: bool) {
    if kitty {
        write_stdout(KITTY_POP_EVENTS);
    }
    apply(&modes.original);
}

/// Installs `handler` for `sig`, blocking `masked` while it runs.
fn install(
    sig: libc::c_int,
    handler: extern "C" fn(libc::c_int),
    masked: &[libc::c_int],
    flags: libc::c_int,
) {
    // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
    let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
    sa.sa_sigaction = handler as *const () as usize;
    // SAFETY: `sa.sa_mask` is a valid stack-local `sigset_t`; async-signal-safe.
    unsafe { libc::sigemptyset(&raw mut sa.sa_mask) };
    for &other in masked {
        // SAFETY: adds one valid signal number to the stack-local mask.
        unsafe { libc::sigaddset(&raw mut sa.sa_mask, other) };
    }
    sa.sa_flags = flags;
    // SAFETY: `sigaction` is async-signal-safe; `sa` is fully initialized.
    let _ = unsafe { libc::sigaction(sig, &raw const sa, std::ptr::null_mut()) };
}

/// Restores the default disposition of `sig` (async-signal-safe).
fn set_default(sig: libc::c_int) {
    set_disposition(sig, libc::SIG_DFL);
}

/// Sets `sig` to `SIG_DFL` or `SIG_IGN` (async-signal-safe).
fn set_disposition(sig: libc::c_int, disposition: libc::sighandler_t) {
    // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
    let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
    sa.sa_sigaction = disposition;
    // SAFETY: `sa.sa_mask` is a valid stack-local `sigset_t`.
    unsafe { libc::sigemptyset(&raw mut sa.sa_mask) };
    // SAFETY: `sigaction` is async-signal-safe; `sa` is fully initialized.
    let _ = unsafe { libc::sigaction(sig, &raw const sa, std::ptr::null_mut()) };
}

/// Blocks or unblocks `sig` for the calling thread (async-signal-safe).
fn set_blocked(sig: libc::c_int, how: libc::c_int) {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` (async-signal-safe) initializes the stack-local set.
    unsafe { libc::sigemptyset(set.as_mut_ptr()) };
    // SAFETY: `sigaddset` (async-signal-safe) adds one valid signal to the initialized set.
    unsafe { libc::sigaddset(set.as_mut_ptr(), sig) };
    // SAFETY: `pthread_sigmask` is async-signal-safe (POSIX.1-2008 TC1); the set is initialized.
    unsafe { libc::pthread_sigmask(how, set.as_ptr(), std::ptr::null_mut()) };
}

extern "C" fn handle_termination_signal(sig: libc::c_int) {
    let _errno = SavedErrno::new();
    // Written before the transition: a stop handler reads it only after it
    // sees `TERMINATING`, so it can never find the state final and this slot
    // still empty.
    let _ = DEFERRED_TERMINATION.compare_exchange(0, sig, Ordering::AcqRel, Ordering::Acquire);
    let left = transition_from(&[ACTIVE, RESTORING, SUSPENDED, RESUMING], TERMINATING);
    if matches!(left, Some(SUSPENDED | RESUMING)) {
        // A stop handler holds the terminal and may still re-apply keyboard
        // mode: it restores the terminal and raises the signal once it sees
        // `TERMINATING`, so this thread leaves both to it.
        return;
    }
    // No stop handler will raise it: this thread does.
    let _ = DEFERRED_TERMINATION.compare_exchange(sig, 0, Ordering::AcqRel, Ordering::Acquire);
    if left.is_none() && DEFERRED_TERMINATION.load(Ordering::Acquire) != 0 {
        // Another termination signal is already deferred to a stop handler,
        // which restores the terminal and ends the process.
        return;
    }
    if left.is_some() {
        let kitty = KITTY_ACTIVE.swap(false, Ordering::AcqRel);
        leave(&saved_modes(), kitty);
    }
    raise_default(sig);
}

/// Called by the stop handler once it sees `TERMINATING`: restores the
/// terminal it may have re-applied, then raises the deferred termination.
fn finish_deferred_termination(modes: &Modes, kitty: bool) {
    leave(modes, kitty);
    KITTY_ACTIVE.store(false, Ordering::Release);
    let sig = DEFERRED_TERMINATION.swap(0, Ordering::AcqRel);
    if sig != 0 {
        raise_default(sig);
    }
}

/// `SIGTSTP` (ncurses model): restore the terminal, stop with the default
/// action, and on `SIGCONT` re-apply keyboard mode, discarding the input
/// typed while the process was stopped.
extern "C" fn handle_stop_signal(sig: libc::c_int) {
    let _errno = SavedErrno::new();
    let held = transition(&[ACTIVE], SUSPENDED);
    let kitty = held && KITTY_ACTIVE.load(Ordering::Acquire);
    let modes = held.then(saved_modes);
    if held {
        INPUT_EPOCH.fetch_add(1, Ordering::AcqRel);
    }
    if let Some(modes) = &modes {
        leave(modes, kitty);
    }
    set_default(sig);
    set_blocked(sig, libc::SIG_UNBLOCK);
    // SAFETY: `raise` is async-signal-safe; the default action stops the
    // process here until `SIGCONT`.
    let _ = unsafe { libc::raise(sig) };
    set_blocked(sig, libc::SIG_BLOCK);
    install(
        sig,
        handle_stop_signal,
        &TERMINATION_SIGNALS,
        libc::SA_RESTART,
    );
    let Some(modes) = modes else {
        return;
    };
    if !transition(&[SUSPENDED], RESUMING) {
        // A termination arrived while stopped; the terminal is still restored.
        finish_deferred_termination(&modes, false);
        return;
    }
    apply(&modes.keyboard);
    // SAFETY: `tcflush` is async-signal-safe; discards unread input on fd 0.
    let _ = unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    INPUT_EPOCH.fetch_add(1, Ordering::AcqRel);
    if kitty {
        write_stdout(KITTY_PUSH_EVENTS);
    }
    if !transition(&[RESUMING], ACTIVE) {
        // A termination handler took over meanwhile: restore and end.
        finish_deferred_termination(&modes, kitty);
    }
}

/// Installs a handler for `sig` only where its disposition is the default.
fn install_if_default(sig: libc::c_int, handler: extern "C" fn(libc::c_int), flags: libc::c_int) {
    // SAFETY: `libc::sigaction` is a C POD struct whose all-zero state is valid.
    let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: queries the current disposition into stack-local `old`.
    if unsafe { libc::sigaction(sig, std::ptr::null(), &raw mut old) } == 0
        && old.sa_sigaction == libc::SIG_DFL
    {
        let mut masked = [libc::SIGTSTP; TERMINATION_SIGNALS.len() + 1];
        masked
            .iter_mut()
            .zip(TERMINATION_SIGNALS)
            .for_each(|(slot, other)| *slot = other);
        install(sig, handler, &masked, flags);
    }
}

pub(super) fn publish(original: libc::termios, keyboard: libc::termios) {
    if !transition(&[INACTIVE], PUBLISHING) {
        return;
    }
    // SAFETY: the `INACTIVE -> PUBLISHING` transition gives this call
    // exclusive access to `SAVED` (see `SavedModes`).
    unsafe {
        (*SAVED.0.get()).write(Modes { original, keyboard });
    }
    KITTY_ACTIVE.store(false, Ordering::Release);
    STATE.store(ACTIVE, Ordering::Release);
    INSTALLED.call_once(|| {
        for sig in TERMINATION_SIGNALS {
            install_if_default(sig, handle_termination_signal, libc::SA_RESETHAND);
        }
        install_if_default(libc::SIGTSTP, handle_stop_signal, libc::SA_RESTART);
    });
}

/// Pushes the Kitty keyboard protocol with `push` while the terminal is held
/// from the stop handler, so a stop cannot pop before the push and push again
/// on resume (two entries on the terminal's stack, one popped at exit). The
/// flag is set first: a termination meanwhile pops, which is harmless on an
/// empty stack. Returns whether the push succeeded.
pub(super) fn push_kitty(push: impl FnOnce() -> bool) -> bool {
    if !transition(&[ACTIVE], RESTORING) {
        return false;
    }
    KITTY_ACTIVE.store(true, Ordering::Release);
    let pushed = push();
    if !pushed {
        KITTY_ACTIVE.store(false, Ordering::Release);
    }
    // `TERMINATING` instead means a termination handler took over; it is final.
    let _ = transition(&[RESTORING], ACTIVE);
    pushed
}

/// Takes the terminal back from the signal handlers before the runtime
/// restores it, so a stop handler resuming later does not re-apply keyboard
/// mode. Waits while a stop handler on another thread holds the terminal.
/// Returns whether the runtime now owns the restore.
pub(super) fn begin_restore() -> bool {
    /// Busy-wait rounds before yielding the processor between checks.
    const SPINS_BEFORE_YIELD: u32 = 64;
    let mut spins = 0_u32;
    loop {
        if transition(&[ACTIVE], RESTORING) {
            KITTY_ACTIVE.store(false, Ordering::Release);
            return true;
        }
        match STATE.load(Ordering::Acquire) {
            // `ACTIVE` again: a stop handler finished between the two reads.
            ACTIVE => {}
            // A stop handler is between a few syscalls; it never waits on
            // this thread, so the wait ends.
            SUSPENDED | RESUMING if spins < SPINS_BEFORE_YIELD => {
                spins += 1;
                std::hint::spin_loop();
            }
            SUSPENDED | RESUMING => std::thread::yield_now(),
            _ => return false,
        }
    }
}

/// Ends a restore begun by `begin_restore`; a termination handler that
/// took over meanwhile keeps its final state.
pub(super) fn end_restore() {
    let _ = transition(&[RESTORING], INACTIVE);
}

/// The input epoch (see `INPUT_EPOCH`).
pub(super) fn input_epoch() -> usize {
    INPUT_EPOCH.load(Ordering::Acquire)
}

pub(super) fn raise_sigint() {
    // SAFETY: standard POSIX self-signal.
    let _ = unsafe { libc::raise(libc::SIGINT) };
}

/// Restores the terminal from the saved modes when keyboard mode is on and no
/// stop handler holds it; for an exit that cannot take the keyboard lock.
pub(super) fn restore_published() {
    if transition(&[ACTIVE], RESTORING) {
        let kitty = KITTY_ACTIVE.swap(false, Ordering::AcqRel);
        leave(&saved_modes(), kitty);
        end_restore();
    }
}
