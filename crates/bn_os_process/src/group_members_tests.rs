// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! One-by-one ending of a group: the order, the refusals, and the listing of
//! a real group.

use std::io;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::{MEMBERS_MAX, Member, end_members, kill_one, leaves_first, list};

const fn member(pid: libc::pid_t, parent: libc::pid_t) -> Member {
    Member { pid, parent }
}

/// A leader 10 with child 11, whose child is 12, and a second child 13; the
/// leader's own parent (1) is outside the group.
const TREE: [Member; 4] = [
    member(10, 1),
    member(11, 10),
    member(13, 10),
    member(12, 11),
];

#[test]
fn the_deepest_members_are_signalled_first_and_the_leader_last() {
    assert_eq!(leaves_first(&TREE), vec![12, 11, 13, 10]);
}

#[test]
fn an_unreadable_parent_and_a_cycle_end_the_chain() {
    assert_eq!(leaves_first(&[member(20, 0), member(21, 20)]), vec![21, 20]);
    assert_eq!(leaves_first(&[member(30, 31), member(31, 30)]).len(), 2);
}

#[test]
fn a_member_already_gone_is_success() {
    let mut signalled = Vec::new();
    let result = end_members(&TREE, |pid| {
        signalled.push(pid);
        Err(io::Error::from_raw_os_error(libc::ESRCH))
    });
    assert!(result.is_ok());
    assert_eq!(signalled, vec![12, 11, 13, 10]);
}

#[test]
fn a_live_member_that_refuses_is_the_error_and_the_rest_are_still_signalled() {
    let mut signalled = Vec::new();
    let result = end_members(&TREE, |pid| {
        signalled.push(pid);
        if pid == 11 {
            Err(io::Error::from_raw_os_error(libc::EPERM))
        } else {
            Ok(())
        }
    });
    assert_eq!(
        result.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EPERM))
    );
    assert_eq!(signalled, vec![12, 11, 13, 10], "one refusal spares no one");
}

#[test]
fn a_real_group_lists_its_leader_and_its_child() {
    use std::os::unix::process::CommandExt as _;
    let mut leader = Command::new("/bin/sh")
        .args(["-c", "sleep 30 & wait"])
        .process_group(0)
        .spawn()
        .expect("spawn the leader");
    let group = libc::pid_t::try_from(leader.id()).expect("pid");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut members = list(group).expect("list the group");
    while members.len() < 2 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        members = list(group).expect("list the group");
    }
    let child = members
        .iter()
        .find(|candidate| candidate.pid != group)
        .copied();
    let ended = end_members(&members, |pid| kill_one(group, pid));
    let _ = leader.wait();
    assert!(ended.is_ok(), "{ended:?}");
    assert!(members.iter().any(|candidate| candidate.pid == group));
    let child = child.expect("the sleep is in the group");
    assert_eq!(child.parent, group, "the sleep's parent is the leader");
    assert_eq!(leaves_first(&members).last(), Some(&group));
}

/// A chain as long as a full listing is ordered without walking it again
/// from every member (a walk from each would take minutes at this size).
#[test]
fn a_full_chain_is_ordered_in_one_pass() {
    let count = libc::pid_t::try_from(MEMBERS_MAX).expect("count");
    let chain: Vec<Member> = (101..101 + count).map(|pid| member(pid, pid - 1)).collect();
    let started = Instant::now();
    let order = leaves_first(&chain);
    let took = started.elapsed();
    let expected: Vec<libc::pid_t> = (101..101 + count).rev().collect();
    assert_eq!(order, expected);
    assert!(took < Duration::from_secs(1), "ordering took {took:?}");
}

fn sleeper() -> Child {
    use std::os::unix::process::CommandExt as _;
    Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("spawn a sleeper")
}

fn pid_of(child: &Child) -> libc::pid_t {
    libc::pid_t::try_from(child.id()).expect("pid")
}

/// A listed pid that is no longer in the group (it ended and the number
/// went to another process, or it moved to another group) is not
/// signalled: it is reported gone.
#[test]
fn a_pid_outside_the_group_is_not_signalled() {
    let mut group_leader = sleeper();
    let mut stranger = sleeper();
    let result = kill_one(pid_of(&group_leader), pid_of(&stranger));
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut ended = stranger.try_wait().expect("wait").is_some();
    while !ended && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        ended = stranger.try_wait().expect("wait").is_some();
    }
    for child in [&mut group_leader, &mut stranger] {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!(
        result.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ESRCH))
    );
    assert!(!ended, "a process of another group was killed");
}

/// A listing the kernel fails is an error, not an empty group: libproc
/// answers both with 0 pids. A buffer with no room for one pid is such a
/// failure (`ENOMEM`).
#[cfg(target_vendor = "apple")]
#[test]
fn a_failed_listing_is_not_an_empty_group() {
    let mut leader = sleeper();
    let listed = super::listed_pids(pid_of(&leader), &mut []);
    let full = super::listed_pids(pid_of(&leader), &mut [0; 4]);
    let _ = leader.kill();
    let _ = leader.wait();
    assert_eq!(
        listed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOMEM))
    );
    assert_eq!(full.ok(), Some(1), "the leader alone is listed");
}
