// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The group of an ended child stays out of reach of other programs: the
//! child is not reaped while its tree names the group to the signal handlers.

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::spawn_gate::{Deferred, SpawnGate, Verdict};
use super::unix::{ProcessTree, is_registered};

fn group_of(child: &Child) -> libc::pid_t {
    libc::pid_t::try_from(child.id()).expect("pid")
}

fn spawn_true() -> Child {
    use std::os::unix::process::CommandExt as _;
    Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .expect("spawn true")
}

fn wait_exited(tree: &ProcessTree, child: &Child) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !tree.child_exited(child).expect("waitid") {
        assert!(Instant::now() < deadline, "the child did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn an_ended_child_is_reported_but_left_for_the_core_to_reap() {
    let mut child = spawn_true();
    let tree = ProcessTree::adopt(&child).expect("adopt");
    wait_exited(&tree, &child);
    // Not reaped yet: the group stays named and the child is still waitable.
    assert!(is_registered(group_of(&child)));
    tree.release_group();
    assert!(!is_registered(group_of(&child)));
    assert!(
        child.try_wait().expect("reap").is_some(),
        "the core reaps it"
    );
}

#[test]
fn releasing_twice_or_dropping_after_release_keeps_another_trees_slot() {
    let mut first = spawn_true();
    let first_tree = ProcessTree::adopt(&first).expect("adopt");
    wait_exited(&first_tree, &first);
    first_tree.release_group();
    first_tree.release_group();
    let mut second = spawn_true();
    let second_tree = ProcessTree::adopt(&second).expect("adopt");
    drop(first_tree);
    assert!(
        is_registered(group_of(&second)),
        "the second group stays named"
    );
    wait_exited(&second_tree, &second);
    drop(second_tree);
    assert!(!is_registered(group_of(&second)));
    let _ = first.wait();
    let _ = second.wait();
}

/// A session started with the interrupt ignored (`nohup`, a background job)
/// keeps it ignored: Ctrl-C handling does not take it over.
#[test]
#[allow(unsafe_code)]
fn an_ignored_interrupt_stays_ignored() {
    // SAFETY: setting a disposition touches no memory of ours.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    crate::cancel_on_interrupt(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        false,
    )));
    // SAFETY: an all-zero `sigaction` is a valid value for the kernel to fill.
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action only reads the current one into `current`.
    let read = unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &raw mut current) };
    assert_eq!(read, 0);
    assert_eq!(current.sa_sigaction, libc::SIG_IGN);
}

#[test]
fn retired_group_waits_for_all_handler_pins() {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    };

    use super::unix::{pin_group, retire_group, unpin_group};

    let mut child = spawn_true();
    let group = group_of(&child);
    let slot = AtomicU64::new(u64::from(group.cast_unsigned()));
    assert_eq!(pin_group(&slot), Some(group));
    assert_eq!(pin_group(&slot), Some(group));

    std::thread::scope(|scope| {
        let (retired, done) = mpsc::channel();
        let slot_ref = &slot;
        scope.spawn(move || {
            retire_group(slot_ref);
            retired.send(()).expect("report completed retirement");
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while slot.load(Ordering::Acquire) & u64::from(u32::MAX) != 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        let next_pin = pin_group(&slot);
        if next_pin.is_some() {
            unpin_group(&slot);
        }
        unpin_group(&slot);
        let completed_with_one_pin = done.try_recv().is_ok();
        let slot_with_one_pin = slot.load(Ordering::Acquire);
        // Drop the final pin before asserting, so a failure cannot strand the
        // scoped thread in retire_group.
        unpin_group(&slot);
        assert!(next_pin.is_none(), "retirement must refuse new pins");
        assert!(
            !completed_with_one_pin,
            "retirement returned with a live pin"
        );
        assert_ne!(slot_with_one_pin, 0, "a pinned slot must stay occupied");
        done.recv_timeout(Duration::from_secs(5))
            .expect("retirement completes");
        assert_eq!(slot.load(Ordering::Acquire), 0);
    });
    child.wait().expect("reap child");
}

const NOTHING: Deferred = Deferred {
    kill_groups: false,
    signal: None,
};

/// A signal that arrives while a child is being started is held for
/// the windows, which end the new group and raise the signal again.
#[test]
fn a_signal_inside_a_spawn_window_is_held_for_the_last_window() {
    let gate = SpawnGate::new();
    assert!(gate.open());
    assert_eq!(gate.on_ending_signal(libc::SIGHUP), Verdict::Held);
    assert!(!gate.open(), "no child starts once a signal is held");
    assert_eq!(
        gate.close(),
        Deferred {
            kill_groups: true,
            signal: Some(libc::SIGHUP),
        }
    );
    assert!(!gate.open(), "shut until the raise ends the program");
}

/// Overlapping windows: each close ends the groups while a kill is
/// pending; only the last raises the signal.
#[test]
fn every_window_ends_the_groups_and_the_last_raises() {
    let gate = SpawnGate::new();
    assert!(gate.open());
    assert!(gate.open());
    assert_eq!(gate.on_ending_signal(libc::SIGTERM), Verdict::Held);
    assert_eq!(
        gate.close(),
        Deferred {
            kill_groups: true,
            signal: None,
        }
    );
    assert_eq!(
        gate.close(),
        Deferred {
            kill_groups: true,
            signal: Some(libc::SIGTERM),
        }
    );
}

/// A second ending signal is never held, so a start that never returns
/// cannot keep the program alive.
#[test]
fn a_second_ending_signal_acts_at_once() {
    let gate = SpawnGate::new();
    assert!(gate.open());
    assert_eq!(gate.on_ending_signal(libc::SIGTERM), Verdict::Held);
    assert_eq!(gate.on_ending_signal(libc::SIGTERM), Verdict::EndNow);
}

/// A signal acting with no window open stops every later start: another
/// thread cannot start a child the handler's scan already passed.
#[test]
fn a_signal_acting_now_refuses_new_windows() {
    let gate = SpawnGate::new();
    assert_eq!(gate.on_ending_signal(libc::SIGHUP), Verdict::EndNow);
    assert!(!gate.open());
    // A window opened before the signal still closes cleanly.
    let gate = SpawnGate::new();
    assert!(gate.open());
    assert_eq!(gate.on_ending_signal(0), Verdict::EndNow);
    assert!(!gate.open());
    assert_eq!(gate.close(), NOTHING);
}

/// A session interrupt only asks the open windows to end the groups.
#[test]
fn an_interrupt_asks_open_windows_to_end_the_groups() {
    let gate = SpawnGate::new();
    gate.on_interrupt();
    assert!(gate.open(), "no window was open: nothing recorded");
    gate.on_interrupt();
    assert!(!gate.open(), "the windows drain before new starts");
    assert_eq!(
        gate.close(),
        Deferred {
            kill_groups: true,
            signal: None,
        }
    );
    assert!(gate.open());
    assert_eq!(gate.close(), NOTHING);
}

/// The table of descriptors may be sparse: a number far above how many are open
/// is kept from the child too.
#[cfg(target_vendor = "apple")]
#[test]
#[allow(unsafe_code)]
fn a_child_does_not_inherit_a_descriptor_with_a_high_number() {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    const HIGH: libc::c_int = 3000;
    let null = std::fs::File::open("/dev/null").expect("open /dev/null");
    // SAFETY: `fcntl` with F_DUPFD takes integers and touches no memory; the copy
    // is not marked close-on-exec, as a socket another thread just created.
    let number = unsafe { libc::fcntl(null.as_raw_fd(), libc::F_DUPFD, HIGH) };
    assert!(number >= HIGH, "{}", std::io::Error::last_os_error());
    // SAFETY: the number was just returned to this test, and nothing else owns it.
    let inheritable = unsafe { OwnedFd::from_raw_fd(number) };
    let policy = bn_host_exec::Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(30),
        capture_limit: 4096,
    };
    let open = bn_host_exec::run("/bin/ls", &["/dev/fd"], &policy, &super::OsProcessControl)
        .unwrap_or_else(|failure| panic!("{} {}", failure.code, failure.cause()))
        .stdout;
    drop(inheritable);
    assert!(
        open.lines().all(|line| line != number.to_string()),
        "the child holds {number}: {open:?}"
    );
}

/// The program ends while a child is being started: no other one starts, and the
/// window of this one ends it when it closes.
#[test]
fn the_end_of_the_program_reaches_a_child_being_started() {
    let gate = SpawnGate::new();
    assert!(gate.open());
    gate.shut();
    assert!(gate.has_open() && !gate.open());
    assert_eq!(
        gate.close(),
        Deferred {
            kill_groups: true,
            signal: None,
        }
    );
    assert!(!gate.has_open() && !gate.open());
}
