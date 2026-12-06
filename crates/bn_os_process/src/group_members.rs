// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Ending a process group one member at a time, for when the kernel refuses
//! the group signal (BDFL decision, 2026-12-05). macOS refuses `killpg` with
//! `EPERM` while the group's only member is its unreaped leader; the leader
//! is kept unreaped on purpose, so its group id is not reused. Each member
//! then gets its own `SIGKILL`, the deepest descendants first, so a parent
//! cannot start a new child after its children were signalled.

use std::collections::HashMap;
use std::io;

/// A member of a process group: its pid and its parent's pid (`0` when the
/// parent cannot be read, as for an unreaped process on macOS).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Member {
    pub(crate) pid: libc::pid_t,
    pub(crate) parent: libc::pid_t,
}

/// Members a group listing holds at most (DEC-70: no unbounded allocation).
/// A larger group is ended in rounds: the listed members are signalled, the
/// group signal is tried again, and the rest are listed again.
pub(crate) const MEMBERS_MAX: usize = 4096;

/// The order in which `members` are signalled: deepest in the parent chain
/// first, the leader last. A parent outside the group ends the chain.
///
/// Each member's depth is found once: a walk up the chain stops at a member
/// whose depth is known, so the whole order costs one pass and a sort, also
/// for a chain as long as a full listing.
pub(crate) fn leaves_first(members: &[Member]) -> Vec<libc::pid_t> {
    let count = members.len();
    let index: HashMap<libc::pid_t, usize> = members
        .iter()
        .enumerate()
        .map(|(at, member)| (member.pid, at))
        .collect();
    let mut depths: Vec<Option<usize>> = vec![None; count];
    let mut on_path = vec![false; count];
    let mut path = Vec::new();
    for start in 0..count {
        if depths[start].is_some() {
            continue;
        }
        path.clear();
        let mut at = start;
        // The depth of the walk's topmost member. A cycle (a pid reused
        // while listing) takes the longest depth a chain can have.
        let top = loop {
            path.push(at);
            on_path[at] = true;
            match index.get(&members[at].parent) {
                None => break 0,
                Some(&parent) if on_path[parent] => break count,
                Some(&parent) => match depths[parent] {
                    Some(depth) => break depth.saturating_add(1).min(count),
                    None => at = parent,
                },
            }
        };
        for (below_top, &walked) in path.iter().rev().enumerate() {
            depths[walked] = Some(top.saturating_add(below_top).min(count));
            on_path[walked] = false;
        }
    }
    let mut ordered: Vec<(usize, libc::pid_t)> = members
        .iter()
        .zip(depths)
        .map(|(member, depth)| (depth.unwrap_or(0), member.pid))
        .collect();
    ordered.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    ordered.into_iter().map(|(_, pid)| pid).collect()
}

/// Sends `SIGKILL` to each of `members` with `kill`, leaves first. A member
/// already gone (`ESRCH`) is success; any other refusal is kept and returned
/// once every member was tried, so one refusal does not spare the rest.
pub(crate) fn end_members(
    members: &[Member],
    mut kill: impl FnMut(libc::pid_t) -> io::Result<()>,
) -> io::Result<()> {
    let mut refused = None;
    for pid in leaves_first(members) {
        if let Err(error) = kill(pid)
            && error.raw_os_error() != Some(libc::ESRCH)
        {
            refused.get_or_insert(error);
        }
    }
    refused.map_or(Ok(()), Err)
}

/// `SIGKILL` to `pid`, a member listed in `group`. A pid that is no longer
/// in the group is reported gone (`ESRCH`) and not signalled: it ended and
/// its number may now name a process outside the tree. An unreaped
/// process has no group left to read, so it is reported gone too; a signal
/// would not reach it either.
#[allow(unsafe_code)]
pub(crate) fn kill_one(group: libc::pid_t, pid: libc::pid_t) -> io::Result<()> {
    // SAFETY: `getpgid` takes an integer and touches no memory of ours.
    if unsafe { libc::getpgid(pid) } != group {
        return Err(io::Error::from_raw_os_error(libc::ESRCH));
    }
    // SAFETY: `kill` takes two integers and touches no memory of ours. The
    // pid was in this tree's group (named while its leader is unreaped) one
    // system call ago; only a member that ends, is reaped and has its number
    // reused in that window could be mistaken for one.
    if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The members of process group `group`, at most [`MEMBERS_MAX`].
///
/// # Errors
///
/// The operating-system error of the listing.
#[cfg(target_vendor = "apple")]
pub(crate) fn list(group: libc::pid_t) -> io::Result<Vec<Member>> {
    let mut pids: Vec<libc::pid_t> = vec![0; MEMBERS_MAX];
    let written = listed_pids(group, &mut pids)?;
    pids.truncate(written);
    Ok(pids
        .into_iter()
        .filter(|pid| *pid > 0)
        .map(|pid| Member {
            pid,
            parent: parent_of(pid),
        })
        .collect())
}

/// Fills `pids` with members of process group `group` and returns how many
/// it wrote; a larger group fills them all.
///
/// # Errors
///
/// The operating-system error of the listing. libproc answers a failed
/// listing with 0 pids, as it answers an empty group; `errno`, cleared
/// before the call, tells them apart.
#[cfg(target_vendor = "apple")]
#[allow(unsafe_code)]
fn listed_pids(group: libc::pid_t, pids: &mut [libc::pid_t]) -> io::Result<usize> {
    let capacity = libc::c_int::try_from(std::mem::size_of_val(pids))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: `__error` takes nothing and returns the address of the
    // calling thread's `errno`.
    let errno = unsafe { libc::__error() };
    // SAFETY: that address is valid and only this thread's for the thread's
    // life; nothing else writes it before the listing below.
    unsafe { *errno = 0 };
    // SAFETY: `pids` is a live buffer of `capacity` bytes the kernel fills
    // with pids; the result is the number of pids written (checked on
    // macOS: a count, not bytes as with `proc_listpids`).
    let written = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), capacity) };
    let error = io::Error::last_os_error();
    match usize::try_from(written) {
        Ok(0) if error.raw_os_error().is_some_and(|code| code != 0) => Err(error),
        Ok(written) => Ok(written.min(pids.len())),
        Err(_) => Err(error),
    }
}

/// The parent pid of `pid`, or `0` when it cannot be read (an unreaped
/// process has no task information left).
#[cfg(target_vendor = "apple")]
#[allow(unsafe_code)]
fn parent_of(pid: libc::pid_t) -> libc::pid_t {
    let size = std::mem::size_of::<libc::proc_bsdinfo>();
    let Ok(size_arg) = libc::c_int::try_from(size) else {
        return 0;
    };
    // SAFETY: an all-zero `proc_bsdinfo` is a valid value to fill in.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a live local of `size` bytes the kernel fills in.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            size_arg,
        )
    };
    if usize::try_from(read).ok() == Some(size) {
        libc::pid_t::try_from(info.pbi_ppid).unwrap_or(0)
    } else {
        0
    }
}

/// The members of process group `group`, at most [`MEMBERS_MAX`], read from
/// `/proc/<pid>/stat`.
///
/// # Errors
///
/// The error of reading `/proc`.
#[cfg(not(target_vendor = "apple"))]
pub(crate) fn list(group: libc::pid_t) -> io::Result<Vec<Member>> {
    let mut members = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        if members.len() >= MEMBERS_MAX {
            break;
        }
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        // A process that ended since the listing has no `stat` left.
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // `pid (comm) state ppid pgrp ...`; `comm` may hold spaces and
        // parentheses, so the fields start after the last `)`.
        let mut fields = stat
            .rsplit_once(')')
            .map(|(_, rest)| rest)
            .unwrap_or_default()
            .split_whitespace()
            .skip(1);
        let parent: Option<libc::pid_t> = fields.next().and_then(|field| field.parse().ok());
        let member_group: Option<libc::pid_t> = fields.next().and_then(|field| field.parse().ok());
        if let (Some(parent), Some(member_group)) = (parent, member_group)
            && member_group == group
        {
            members.push(Member { pid, parent });
        }
    }
    Ok(members)
}

#[cfg(test)]
#[path = "group_members_tests.rs"]
mod tests;
