// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Process control for `HOST.Exec` (BDFL decision, 2026-11-06): the one
//! place its operating-system calls live, so the `bn_host_exec` core stays
//! safe Rust. Both adapters hand [`OsProcessControl`] to `bn_host_exec::run`.
//! A timeout ends the child and everything it started (BDFL decision,
//! 2026-11-05).
//!
//! Unix: the child leads a new process group, and the timeout sends
//! `SIGKILL` to the group. The kernel keeps a process-group id in use while
//! any member lives, so while one does the id names this tree alone. Once the
//! child is reaped and the last member is gone, that id can be reused.
//! Before reaping, the core removes the group from the signal registry and
//! waits for any handler already using its id.
//!
//! Windows: the child is assigned to a job object, and the timeout
//! terminates the job.
//!
//! The end of the program ends the trees of the calls still running (BDFL
//! decision, 2026-12-31): an exit handler on Unix; on Windows the system ends the
//! job when the last handle to it closes, which the end of the process does.
//!
//! A descendant that leaves the tree on purpose (`setsid`, or a job breakaway)
//! is outside it; its inherited pipe ends keep the capture threads alive
//! until it exits (recorded as an open issue).

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "third-tier lint"
)]

pub mod standard_stream;

use std::io;
use std::process::Child;

use bn_host_exec::{ContainedTree, ProcessControl};

#[cfg(unix)]
use unix::ProcessTree;
#[cfg(windows)]
use windows::ProcessTree;

/// The result of the call that ends a tree: a tree that is already gone is
/// success.
type KillResult = io::Result<()>;

/// The operating system's process control: a process group (Unix) or a
/// job object (Windows) per call.
#[derive(Clone, Copy, Debug, Default)]
pub struct OsProcessControl;

impl ProcessControl for OsProcessControl {
    #[cfg(target_vendor = "apple")]
    fn keep_only_streams(&self, command: &mut std::process::Command) {
        descriptors::keep_only_streams(command);
    }

    fn contain(&self, child: &Child) -> io::Result<Box<dyn ContainedTree>> {
        Ok(Box::new(ProcessTree::adopt(child)?))
    }

    #[cfg(unix)]
    fn open_spawn_window(
        &self,
    ) -> Result<Box<dyn bn_host_exec::SpawnWindow>, bn_host_exec::SpawnRefusal> {
        let window: Box<dyn bn_host_exec::SpawnWindow> = Box::new(unix::OpenSpawn::open()?);
        Ok(window)
    }

    #[cfg(windows)]
    fn open_spawn_window(
        &self,
    ) -> Result<Box<dyn bn_host_exec::SpawnWindow>, bn_host_exec::SpawnRefusal> {
        let window: Box<dyn bn_host_exec::SpawnWindow> = Box::new(windows::OpenSpawn::open()?);
        Ok(window)
    }
}

impl ContainedTree for ProcessTree {
    fn kill(&self) -> io::Result<()> {
        self.kill_tree()
    }

    fn exited(&self, child: &mut Child) -> io::Result<bool> {
        self.child_exited(child)
    }

    fn release(&self) {
        self.release_group();
    }
}

/// Makes the terminal's interrupt (Ctrl-C) stop the running work instead of
/// ending the program: it sets `flag`, and on Unix also ends the live
/// `HOST.Exec` process groups. For an interactive session (`bnr`), which
/// checks `flag` while a turn runs; `flag` lives until the process ends.
pub fn cancel_on_interrupt(flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    #[cfg(unix)]
    unix::cancel_on_interrupt(flag);
    #[cfg(windows)]
    windows::cancel_on_interrupt(flag);
}

#[cfg(unix)]
mod group_members;

/// The descriptors a child gets on Apple systems. There a socket or a pipe is
/// created first and marked close-on-exec after it, so a child another thread
/// starts between the two gets it and keeps it open while it lives: a connection
/// this program closed does not end, and neither does the output of another child.
#[cfg(target_vendor = "apple")]
mod descriptors {
    use std::io;
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;

    /// Makes the child of `command` close, when it runs its program, every
    /// descriptor but its three streams.
    #[allow(unsafe_code)]
    pub(super) fn keep_only_streams(command: &mut Command) {
        // SAFETY: the closure runs in the child between `fork` and `exec`, where
        // only async-signal-safe work is allowed: it makes system calls, and
        // neither allocates nor takes a lock.
        unsafe { command.pre_exec(close_on_exec) };
    }

    /// Marks every descriptor of this process but its three streams. The child
    /// has one thread, so its descriptors do not change meanwhile.
    ///
    /// # Errors
    ///
    /// The operating-system error.
    #[allow(unsafe_code)]
    fn close_on_exec() -> io::Result<()> {
        for descriptor in libc::STDERR_FILENO + 1..table_size() {
            // SAFETY: `fcntl` with F_SETFD takes integers and touches no memory.
            if unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
                let error = io::Error::last_os_error();
                // A number that is not in use.
                if error.raw_os_error() != Some(libc::EBADF) {
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// A number above every descriptor of this process. Asked for a list with no
    /// room for it, the system answers with the size of the descriptor table,
    /// not with how many are open; a test holds it to that.
    #[allow(unsafe_code)]
    fn table_size() -> libc::c_int {
        // SAFETY: `getpid` takes nothing and touches no memory.
        let process = unsafe { libc::getpid() };
        // SAFETY: the buffer is null and its size 0, so nothing is written.
        let bytes = unsafe {
            libc::proc_pidinfo(process, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0)
        };
        if bytes > 0 {
            return bytes / libc::PROC_PIDLISTFD_SIZE;
        }
        // A sandbox may withhold it. The limit of the process bounds its
        // descriptors too, unless it was lowered after they were opened.
        // SAFETY: `getdtablesize` takes nothing and touches no memory.
        unsafe { libc::getdtablesize() }
    }
}

#[cfg(unix)]
mod unix {
    use super::group_members;
    use super::{Child, KillResult};

    /// Rounds of one-by-one signals before a group that keeps refilling
    /// its listing is a failure (bounded).
    const MEMBER_ROUNDS: usize = 16;
    use bn_host_exec::SpawnRefusal;
    use std::io;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Once};

    /// Process groups of `HOST.Exec` calls that can be live at once and still
    /// be ended by a signal to the program; a group past this many is ended by
    /// its timeout only.
    const LIVE_GROUPS_MAX: usize = 256;
    /// An empty slot of [`LIVE_GROUPS`].
    const NO_GROUP: u64 = 0;
    /// Low bits hold the group. Each handler using it adds one high-word unit.
    const GROUP_MASK: u64 = u32::MAX as u64;
    const HANDLER_PIN: u64 = 1 << u32::BITS;
    /// A [`ProcessTree`] that holds no slot of [`LIVE_GROUPS`].
    const NO_SLOT: usize = usize::MAX;
    /// The signals that end a program and must end its Exec children: the
    /// terminal's interrupt and hang-up, and a termination request.
    const ENDING_SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    /// The live groups, in slots a signal handler can read: atomics only, no
    /// lock and no allocation.
    static LIVE_GROUPS: [AtomicU64; LIVE_GROUPS_MAX] =
        [const { AtomicU64::new(NO_GROUP) }; LIVE_GROUPS_MAX];
    static INSTALL: Once = Once::new();

    /// The child leads its own group, so the terminal's Ctrl-C reaches the
    /// program and not the child. This handler ends every live group and then
    /// lets the signal end the program as it would have: default action,
    /// raised again. It calls only async-signal-safe functions.
    #[allow(unsafe_code)]
    extern "C" fn end_groups_then_reraise(signal: libc::c_int) {
        if SPAWN_GATE.on_ending_signal(signal) == Verdict::Held {
            // A child is being started: the window ends it and re-raises.
            return;
        }
        kill_live_groups();
        // SAFETY: `signal` and `raise` are async-signal-safe; the signal is
        // blocked while this handler runs, so it is delivered with its
        // default action as soon as the handler returns.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
        // SAFETY: as above.
        unsafe { libc::raise(signal) };
    }

    /// Whether `group` is named to the signal handlers (tests).
    #[cfg(test)]
    pub(crate) fn is_registered(group: libc::pid_t) -> bool {
        LIVE_GROUPS.iter().any(|slot| {
            slot.load(Ordering::Acquire) & GROUP_MASK == u64::from(group.cast_unsigned())
        })
    }

    pub(super) fn pin_group(slot: &AtomicU64) -> Option<libc::pid_t> {
        let state = slot
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                if state & GROUP_MASK == NO_GROUP {
                    return None;
                }
                state.checked_add(HANDLER_PIN)
            })
            .ok()?;
        libc::pid_t::try_from(state & GROUP_MASK).ok()
    }

    pub(super) fn unpin_group(slot: &AtomicU64) {
        slot.fetch_sub(HANDLER_PIN, Ordering::Release);
    }

    pub(super) fn retire_group(slot: &AtomicU64) {
        // Stop new handlers first. The slot cannot be reused until
        // every handler that pinned the old group finishes its kill.
        slot.fetch_and(!GROUP_MASK, Ordering::AcqRel);
        loop {
            let state = slot.load(Ordering::Acquire);
            if state == NO_GROUP || state & GROUP_MASK != NO_GROUP {
                return;
            }
            std::thread::yield_now();
        }
    }

    /// How long the end of the program waits for the starts in progress. It is
    /// the wait for the streams of an ended tree: a start that takes longer does
    /// not hold the program, and ends its child itself when it returns.
    const START_DRAIN: std::time::Duration = std::time::Duration::from_secs(2);
    const START_POLL: std::time::Duration = std::time::Duration::from_millis(1);

    /// Runs when the program ends by itself (the end of `Start`, `STOP`, an
    /// error): no child starts any more, and the live groups end. It allocates
    /// nothing and takes no lock, as other threads still run.
    extern "C" fn end_groups_at_exit() {
        SPAWN_GATE.shut();
        let mut waited = std::time::Duration::ZERO;
        while SPAWN_GATE.has_open() && waited < START_DRAIN {
            std::thread::sleep(START_POLL);
            waited += START_POLL;
        }
        kill_live_groups();
    }

    /// Installs, once, what ends the live groups with the program.
    #[allow(unsafe_code)]
    fn install_handlers() {
        install_signal_handlers();
        // SAFETY: the handler is a plain `extern "C"` function without
        // arguments that lives as long as the process, and does not panic.
        unsafe { libc::atexit(end_groups_at_exit) };
    }

    /// Ends every live group. Async-signal-safe: atomics and `kill` only.
    #[allow(unsafe_code)]
    fn kill_live_groups() {
        for slot in &LIVE_GROUPS {
            if let Some(group) = pin_group(slot) {
                // SAFETY: `kill` is on the POSIX list of async-signal-safe
                // functions and touches no memory; a negative pid names the
                // group (`killpg` is not on that list).
                unsafe { libc::kill(-group, libc::SIGKILL) };
                unpin_group(slot);
            }
        }
    }

    /// Open spawn windows and what ending signals left for them, in one
    /// atomic word so a handler and a window never both miss a signal:
    /// - the low word counts open windows;
    /// - [`PENDING_KILL`]: a signal arrived while a window was open, so a
    ///   closing window ends the live groups (its child is named by then);
    /// - the bits at [`SIGNAL_SHIFT`]: an ending signal the last window to
    ///   close raises again;
    /// - [`TERMINATING`]: an ending signal is acting now.
    ///
    /// No window opens once a signal is recorded or acting, or while a kill
    /// is pending: the count drains and no child starts that the handler
    /// could no longer reach.
    pub(crate) struct SpawnGate {
        state: AtomicU64,
    }

    const OPEN_MASK: u64 = u32::MAX as u64;
    const PENDING_KILL: u64 = 1 << u32::BITS;
    const SIGNAL_SHIFT: u32 = u32::BITS + 1;
    /// Signal numbers fit in eight bits on every Unix Basic Next targets.
    const SIGNAL_MASK: u64 = 0xFF << SIGNAL_SHIFT;
    const TERMINATING: u64 = 1 << (SIGNAL_SHIFT + 8);

    /// What an ending signal does in its handler.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum Verdict {
        /// A child is being started: the windows act on the signal.
        Held,
        /// End the live groups and raise the signal again now.
        EndNow,
    }

    /// What a closing window must do.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) struct Deferred {
        pub(crate) kill_groups: bool,
        pub(crate) signal: Option<libc::c_int>,
    }

    impl SpawnGate {
        pub(crate) const fn new() -> Self {
            Self {
                state: AtomicU64::new(0),
            }
        }

        /// Opens a window; `false` once an ending signal is recorded or
        /// acting, or while an interrupt is ending the open windows (or the
        /// count is full); no child may start then.
        pub(crate) fn open(&self) -> bool {
            self.state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                    let refused = state & (TERMINATING | SIGNAL_MASK | PENDING_KILL) != 0
                        || state & OPEN_MASK == OPEN_MASK;
                    (!refused).then_some(state + 1)
                })
                .is_ok()
        }

        /// From the handler of an ending signal. Held only when a window is
        /// open and no ending signal is recorded yet: a second one acts at
        /// once, so a start that never returns cannot hold it back. Atomics
        /// only.
        pub(crate) fn on_ending_signal(&self, signal: libc::c_int) -> Verdict {
            let recorded = u64::try_from(signal)
                .ok()
                .filter(|number| (1..=SIGNAL_MASK >> SIGNAL_SHIFT).contains(number))
                .map_or(0, |number| number << SIGNAL_SHIFT);
            let mut verdict = Verdict::EndNow;
            let _ = self
                .state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                    let hold = recorded != 0
                        && state & OPEN_MASK != 0
                        && state & (SIGNAL_MASK | TERMINATING) == 0;
                    verdict = if hold { Verdict::Held } else { Verdict::EndNow };
                    Some(if hold {
                        state | PENDING_KILL | recorded
                    } else {
                        state | TERMINATING
                    })
                });
            verdict
        }

        /// From the interrupt handler of a session: asks the open windows to
        /// end the live groups. Atomics only.
        pub(crate) fn on_interrupt(&self) {
            let _ = self
                .state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                    // Always a write, even with no window open: the next `open`
                    // reads it, and so sees the session flag set before it.
                    Some(if state & OPEN_MASK == 0 {
                        state
                    } else {
                        state | PENDING_KILL
                    })
                });
        }

        /// The program is ending by itself: no window opens from now on, and an
        /// open one ends its child when it closes.
        pub(crate) fn shut(&self) {
            self.state
                .fetch_or(TERMINATING | PENDING_KILL, Ordering::AcqRel);
        }

        /// Whether a child is being started.
        pub(crate) fn has_open(&self) -> bool {
            self.state.load(Ordering::Acquire) & OPEN_MASK != 0
        }

        /// Closes one window. Every close ends the live groups while a kill
        /// is pending; the last one clears what was recorded and takes the
        /// signal to raise, leaving the gate terminating so no window opens
        /// before the raise ends the program.
        pub(crate) fn close(&self) -> Deferred {
            let previous = self
                .state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                    Some(match state & OPEN_MASK {
                        0 => state,
                        // A signal to raise keeps the gate shut until the
                        // raise ends the program.
                        1 if state & SIGNAL_MASK != 0 => TERMINATING,
                        1 => state & TERMINATING,
                        _ => state - 1,
                    })
                })
                .unwrap_or(0);
            let last = previous & OPEN_MASK == 1;
            let number = (previous & SIGNAL_MASK) >> SIGNAL_SHIFT;
            Deferred {
                kill_groups: previous & OPEN_MASK != 0 && previous & PENDING_KILL != 0,
                signal: libc::c_int::try_from(number)
                    .ok()
                    .filter(|signal| last && *signal != 0),
            }
        }
    }

    static SPAWN_GATE: SpawnGate = SpawnGate::new();

    /// Live groups plus open spawn windows. A window opens only below
    /// [`LIVE_GROUPS_MAX`], so the child it starts always finds a slot of
    /// [`LIVE_GROUPS`]: no child runs unnamed to the signal handlers.
    static LIVE_RESERVED: AtomicUsize = AtomicUsize::new(0);

    /// [`bn_host_exec::SpawnWindow`] on Unix: reserves a live-group slot and
    /// installs the handlers before the spawn and, on drop, does what a
    /// signal held back during it asked.
    pub(crate) struct OpenSpawn {
        /// Whether the gate counted this window (it is reserved either way).
        counted: bool,
    }

    impl OpenSpawn {
        /// Refused when the live groups are at capacity, the program is
        /// ending on a signal, or the session was interrupted in the running
        /// turn: no child starts.
        pub(crate) fn open() -> Result<Self, SpawnRefusal> {
            INSTALL.call_once(install_handlers);
            LIVE_RESERVED
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |reserved| {
                    (reserved < LIVE_GROUPS_MAX).then_some(reserved + 1)
                })
                .map_err(|_| SpawnRefusal::AtCapacity)?;
            let window = Self {
                counted: SPAWN_GATE.open(),
            };
            // Checked after the window is counted: an interrupt that the gate
            // saw with no window open set the flag before it, so it is seen
            // here; dropping the window closes it.
            if !window.counted || session_interrupted() {
                return Err(SpawnRefusal::Stopping);
            }
            Ok(window)
        }
    }

    impl bn_host_exec::SpawnWindow for OpenSpawn {}

    impl Drop for OpenSpawn {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            LIVE_RESERVED.fetch_sub(1, Ordering::AcqRel);
            if !self.counted {
                return;
            }
            let deferred = SPAWN_GATE.close();
            if deferred.kill_groups {
                kill_live_groups();
            }
            if let Some(signal) = deferred.signal {
                // SAFETY: `signal` and `raise` take integers and touch no
                // memory; the default action ends the program as the signal
                // would have, now that the new child's group is ended too.
                unsafe { libc::signal(signal, libc::SIG_DFL) };
                // SAFETY: as above.
                unsafe { libc::raise(signal) };
            }
        }
    }

    /// The pid `waitid` reported, 0 when no child changed state.
    #[cfg(target_vendor = "apple")]
    const fn signalled_pid(info: &libc::siginfo_t) -> libc::pid_t {
        info.si_pid
    }

    /// The pid `waitid` reported, 0 when no child changed state.
    #[cfg(not(target_vendor = "apple"))]
    #[allow(unsafe_code)]
    fn signalled_pid(info: &libc::siginfo_t) -> libc::pid_t {
        // SAFETY: `waitid` filled `info` for a child-state change, or left
        // it zeroed, so the pid member of the union is the one to read.
        unsafe { info.si_pid() }
    }

    /// The flag the terminal's interrupt sets once [`cancel_on_interrupt`]
    /// ran: a leaked `Arc`, so it lives until the process ends.
    static INTERRUPT_FLAG: AtomicPtr<AtomicBool> = AtomicPtr::new(std::ptr::null_mut());

    /// Ctrl-C in an interactive session: ends the live groups and asks the
    /// running work to stop, and the program goes on. Async-signal-safe.
    #[allow(unsafe_code)]
    extern "C" fn end_groups_then_cancel(_signal: libc::c_int) {
        // First the flag, then the windows, then the scan. A window that
        // opens after the gate saw no window sees the flag and refuses; a
        // window already open ends its child on close; a child named after
        // the scan passed its slot is ended by its window.
        let flag = INTERRUPT_FLAG.load(Ordering::Acquire);
        if !flag.is_null() {
            // SAFETY: `flag` came from `Arc::into_raw` and is never released,
            // so it points to a live `AtomicBool`; a store is lock-free.
            unsafe { &*flag }.store(true, Ordering::Release);
        }
        SPAWN_GATE.on_interrupt();
        kill_live_groups();
    }

    /// Whether the session's interrupt flag is set: the running turn is
    /// being stopped, so it starts no child.
    #[allow(unsafe_code)]
    fn session_interrupted() -> bool {
        let flag = INTERRUPT_FLAG.load(Ordering::Acquire);
        // SAFETY: as in `end_groups_then_cancel`: a leaked, live `AtomicBool`.
        !flag.is_null() && unsafe { &*flag }.load(Ordering::Acquire)
    }

    /// See [`super::cancel_on_interrupt`].
    #[allow(unsafe_code)]
    pub(crate) fn cancel_on_interrupt(flag: Arc<AtomicBool>) {
        // A second call replaces the flag; the first one stays leaked, as the
        // handler may be reading it right now.
        INTERRUPT_FLAG.store(Arc::into_raw(flag).cast_mut(), Ordering::Release);
        // The Exec handler must not take SIGINT over later: it installs only
        // where the disposition is still the default.
        INSTALL.call_once(install_handlers);
        // An interrupt the process was started to ignore (`nohup`, a
        // background job) stays ignored.
        // SAFETY: an all-zero `sigaction` is a valid value for the kernel to
        // overwrite.
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null new action only reads the current one into
        // `current`, a live local.
        let read = unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &raw mut current) };
        if read == 0 && current.sa_sigaction == libc::SIG_IGN {
            return;
        }
        // SAFETY: an all-zero `sigaction` is a valid value to fill in.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = (end_groups_then_cancel as *const ()).expose_provenance();
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: `action` is a live, fully initialised local; the handler
        // is a plain `extern "C"` function that lives forever.
        unsafe { libc::sigaction(libc::SIGINT, &raw const action, std::ptr::null_mut()) };
    }

    /// Installs the handler for each ending signal whose disposition is still
    /// the default: a handler the program or its host installed is kept, and
    /// an ignored signal stays ignored.
    #[allow(unsafe_code)]
    fn install_signal_handlers() {
        for signal in ENDING_SIGNALS {
            // SAFETY: an all-zero `sigaction` is a valid value for the kernel
            // to overwrite.
            let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: a null new action only reads the current one into
            // `current`, a live local.
            if unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut current) } != 0
                || current.sa_sigaction != libc::SIG_DFL
            {
                continue;
            }
            // SAFETY: as above.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = (end_groups_then_reraise as *const ()).expose_provenance();
            action.sa_flags = libc::SA_RESTART;
            // SAFETY: `action` is a live, fully initialised local; the
            // handler is a plain `extern "C"` function that lives forever.
            unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) };
        }
    }

    /// The process group a child leads, registered until the core releases
    /// it, which it does before it reaps the child.
    pub(crate) struct ProcessTree {
        group: libc::pid_t,
        /// The index in [`LIVE_GROUPS`], or [`NO_SLOT`] once released.
        slot: AtomicUsize,
    }

    impl Drop for ProcessTree {
        fn drop(&mut self) {
            self.release_group();
        }
    }

    impl ProcessTree {
        /// Names the tree of a child the core started in a new process group.
        ///
        /// # Errors
        ///
        /// Never fails on Unix; the signature matches Windows, where the
        /// child must be assigned to a job.
        pub(crate) fn adopt(child: &Child) -> io::Result<Self> {
            let group = libc::pid_t::try_from(child.id())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            INSTALL.call_once(install_handlers);
            let slot = LIVE_GROUPS
                .iter()
                .position(|slot| {
                    slot.compare_exchange(
                        NO_GROUP,
                        u64::from(group.cast_unsigned()),
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
                })
                .ok_or_else(|| {
                    io::Error::other(bn_catalog::text("exec", "run.live_groups_full"))
                })?;
            LIVE_RESERVED.fetch_add(1, Ordering::AcqRel);
            Ok(Self {
                group,
                slot: AtomicUsize::new(slot),
            })
        }

        /// Takes the group out of [`LIVE_GROUPS`]; a second call does nothing.
        /// The slot is taken from `self` first, and cleared only while it
        /// still holds this group.
        pub(crate) fn release_group(&self) {
            let slot = self.slot.swap(NO_SLOT, Ordering::AcqRel);
            if let Some(entry) = LIVE_GROUPS.get(slot) {
                retire_group(entry);
                LIVE_RESERVED.fetch_sub(1, Ordering::AcqRel);
            }
        }

        /// Whether the group leader ended, leaving it unreaped: a zombie
        /// leader keeps its pid, and so the group id, from reuse.
        ///
        /// # Errors
        ///
        /// The operating-system error of `waitid`.
        #[allow(unsafe_code)]
        pub(crate) fn child_exited(&self, _child: &Child) -> io::Result<bool> {
            let id = libc::id_t::try_from(self.group)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            // SAFETY: an all-zero `siginfo_t` is a valid value; with WNOHANG
            // its pid stays 0 when the child has not ended.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a live local the kernel fills in; WNOWAIT
            // leaves the child waitable, so `Child::wait` still reaps it.
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    id,
                    &raw mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result != 0 {
                let error = io::Error::last_os_error();
                return if error.kind() == io::ErrorKind::Interrupted {
                    Ok(false)
                } else {
                    Err(error)
                };
            }
            Ok(signalled_pid(&info) != 0)
        }

        /// Sends `SIGKILL` to every member of the group. When the kernel
        /// refuses the group signal (`EPERM`: on macOS a group whose only
        /// member is the unreaped leader), each member is signalled on its
        /// own, leaves first.
        ///
        /// # Errors
        ///
        /// The operating-system error, except that an empty group or member
        /// (`ESRCH`) is success.
        #[allow(unsafe_code)]
        pub(crate) fn kill_tree(&self) -> KillResult {
            // SAFETY: `killpg` takes two integers and touches no memory of
            // ours. `group` is the id of a group this call created; its
            // leader is reaped only after the tree is released, so the id is
            // not reused while the tree can still be asked to end it.
            let result = unsafe { libc::killpg(self.group, libc::SIGKILL) };
            if result == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ESRCH) => Ok(()),
                Some(libc::EPERM) => self.kill_members(),
                _ => Err(error),
            }
        }

        /// Signals the members of the group one by one, in rounds of at
        /// most `MEMBERS_MAX`, until a listing is not full.
        fn kill_members(&self) -> KillResult {
            for _ in 0..MEMBER_ROUNDS {
                let members = group_members::list(self.group)?;
                group_members::end_members(&members, |pid| {
                    group_members::kill_one(self.group, pid)
                })?;
                if members.len() < group_members::MEMBERS_MAX {
                    return Ok(());
                }
            }
            Err(io::Error::from_raw_os_error(libc::EPERM))
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Child, KillResult};
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::ptr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use windows_sys::Win32::Foundation::{FALSE, TRUE};
    use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};

    /// The flag Ctrl-C sets once [`cancel_on_interrupt`] ran: a leaked `Arc`,
    /// so it lives until the process ends.
    static INTERRUPT_FLAG: AtomicPtr<AtomicBool> = AtomicPtr::new(ptr::null_mut());

    /// Ctrl-C in an interactive session asks the running work to stop and
    /// keeps the program; other console events keep their default handling.
    #[allow(unsafe_code)]
    unsafe extern "system" fn on_console_event(event: u32) -> windows_sys::core::BOOL {
        if event != CTRL_C_EVENT {
            return FALSE;
        }
        let flag = INTERRUPT_FLAG.load(Ordering::Acquire);
        if flag.is_null() {
            return FALSE;
        }
        // SAFETY: `flag` came from `Arc::into_raw` and is never released, so
        // it points to a live `AtomicBool`.
        unsafe { &*flag }.store(true, Ordering::Release);
        TRUE
    }

    /// A spawn window on Windows: a Ctrl-C reaches the children that exist
    /// when it is pressed, so a turn it interrupted starts no new child.
    pub(crate) struct OpenSpawn;

    impl OpenSpawn {
        /// Refused while the session is interrupted in the running turn.
        #[allow(unsafe_code)]
        pub(crate) fn open() -> Result<Self, bn_host_exec::SpawnRefusal> {
            let flag = INTERRUPT_FLAG.load(Ordering::Acquire);
            // SAFETY: `flag` came from `Arc::into_raw` and is never released.
            let interrupted = !flag.is_null() && unsafe { &*flag }.load(Ordering::Acquire);
            if interrupted {
                return Err(bn_host_exec::SpawnRefusal::Stopping);
            }
            Ok(Self)
        }
    }

    impl bn_host_exec::SpawnWindow for OpenSpawn {}

    /// See [`super::cancel_on_interrupt`].
    #[allow(unsafe_code)]
    pub(crate) fn cancel_on_interrupt(flag: Arc<AtomicBool>) {
        INTERRUPT_FLAG.store(Arc::into_raw(flag).cast_mut(), Ordering::Release);
        // SAFETY: the handler is a plain function that lives forever; adding
        // it only appends to the process's console handler list.
        unsafe { SetConsoleCtrlHandler(Some(on_console_event), TRUE) };
    }
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    /// The exit code of a process the job terminates.
    const TERMINATED_EXIT_CODE: u32 = 1;

    /// A job object holding the child and what it starts.
    pub struct ProcessTree {
        job: HANDLE,
    }

    impl ProcessTree {
        /// Puts a spawned child in a new job. The child was created suspended
        /// (`CREATE_SUSPENDED`); after the assignment, its thread is resumed,
        /// ensuring no descendant can escape containment.
        ///
        /// # Errors
        ///
        /// The operating-system error when the job cannot be created, the
        /// child cannot be assigned to it, or the thread cannot be resumed.
        #[allow(unsafe_code)]
        pub(crate) fn adopt(child: &Child) -> io::Result<Self> {
            // SAFETY: both arguments may be null: no security attributes and
            // an unnamed job. The returned handle is checked and closed in
            // `Drop`.
            let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let tree = Self { job };
            tree.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
            // SAFETY: `job` is the live handle above; the process handle is
            // owned by `child`, which outlives this call.
            let assigned = unsafe {
                AssignProcessToJobObject(tree.job, child.as_raw_handle().cast::<c_void>())
            };
            if assigned == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `child.id()` is the live process ID. We resume its
            // thread after assigning it to the job object so nothing it
            // starts can escape the job.
            unsafe { resume_process(child.id()) }?;
            Ok(tree)
        }

        /// Whether the child ended. A job, not a group id, contains the tree,
        /// so reaping the child here reaches no other program.
        ///
        /// # Errors
        ///
        /// The operating-system error.
        #[allow(clippy::unused_self, reason = "the same call as the Unix tree")]
        pub(crate) fn child_exited(&self, child: &mut Child) -> io::Result<bool> {
            child.try_wait().map(|status| status.is_some())
        }

        /// The call is over: closing the job no longer ends its processes, so a
        /// background process of a call that finished keeps running.
        pub(crate) fn release_group(&self) {
            // A refusal leaves the limit, and the processes end with the job.
            drop(self.limit(0));
        }

        /// Sets the limits of the job to `flags` alone.
        #[allow(unsafe_code)]
        fn limit(&self, flags: u32) -> io::Result<()> {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = flags;
            let size = u32::try_from(std::mem::size_of_val(&limits))
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            // SAFETY: `job` is a live job handle owned by `self`; `limits` is a
            // live local of the type that the class names, with its own size.
            let set = unsafe {
                SetInformationJobObject(
                    self.job,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast::<c_void>(),
                    size,
                )
            };
            if set == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Terminates every process of the job.
        ///
        /// # Errors
        ///
        /// The operating-system error.
        #[allow(unsafe_code)]
        pub(crate) fn kill_tree(&self) -> KillResult {
            // SAFETY: `job` is a live job handle owned by `self`.
            if unsafe { TerminateJobObject(self.job, TERMINATED_EXIT_CODE) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }

    #[allow(unsafe_code)]
    unsafe fn resume_process(pid: u32) -> io::Result<()> {
        // SAFETY: `TH32CS_SNAPTHREAD` creates a snapshot of all threads.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let Ok(dw_size) = u32::try_from(std::mem::size_of::<THREADENTRY32>()) else {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        };
        let mut entry = THREADENTRY32 {
            dwSize: dw_size,
            cntUsage: 0,
            th32ThreadID: 0,
            th32OwnerProcessID: 0,
            tpBasePri: 0,
            tpDeltaPri: 0,
            dwFlags: 0,
        };
        // SAFETY: `snapshot` is valid; `entry` size is initialized.
        let mut success = unsafe { Thread32First(snapshot, &raw mut entry) };
        let mut resumed = false;
        while success != 0 {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: thread handle opened for resume rights.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if !thread.is_null() {
                    // SAFETY: valid thread handle.
                    let count = unsafe { ResumeThread(thread) };
                    // SAFETY: valid thread handle.
                    unsafe { CloseHandle(thread) };
                    if count != u32::MAX {
                        resumed = true;
                    }
                }
            }
            // SAFETY: `snapshot` is valid.
            success = unsafe { Thread32Next(snapshot, &raw mut entry) };
        }
        // SAFETY: closing snapshot handle.
        unsafe { CloseHandle(snapshot) };
        if resumed {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    impl Drop for ProcessTree {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            self.release_group();
            // SAFETY: `job` is owned by `self` and closed once.
            unsafe { CloseHandle(self.job) };
        }
    }
}

#[cfg(all(test, unix))]
#[path = "unix_tests.rs"]
mod unix_tests;
