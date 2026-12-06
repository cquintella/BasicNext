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
pub(crate) fn leaves_first(members: &[Member]) -> Vec<libc::pid_t> {
    let depth = |member: &Member| {
        let mut depth = 0_usize;
        let mut parent = member.parent;
        // The chain is at most as long as the group; a cycle (a pid reused
        // while listing) ends there too.
        while depth < members.len() {
            match members.iter().find(|other| other.pid == parent) {
                Some(other) => {
                    depth += 1;
                    parent = other.parent;
                }
                None => break,
            }
        }
        depth
    };
    let mut ordered: Vec<(usize, libc::pid_t)> = members
        .iter()
        .map(|member| (depth(member), member.pid))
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

/// `SIGKILL` to one process.
#[allow(unsafe_code)]
pub(crate) fn kill_one(pid: libc::pid_t) -> io::Result<()> {
    // SAFETY: `kill` takes two integers and touches no memory of ours. The
    // pid was listed as a member of a group whose leader is unreaped, so the
    // group id, and a member pid still in it, name this tree.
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
#[allow(unsafe_code)]
pub(crate) fn list(group: libc::pid_t) -> io::Result<Vec<Member>> {
    let pid_bytes = std::mem::size_of::<libc::pid_t>();
    let mut pids: Vec<libc::pid_t> = vec![0; MEMBERS_MAX];
    let capacity = libc::c_int::try_from(MEMBERS_MAX * pid_bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: the buffer is a live allocation of `capacity` bytes the
    // kernel fills with pids; the result is the number of pids written
    // (checked on macOS: a count, not bytes as with `proc_listpids`).
    let written = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), capacity) };
    let written = usize::try_from(written).map_err(|_| io::Error::last_os_error())?;
    pids.truncate(written.min(MEMBERS_MAX));
    Ok(pids
        .into_iter()
        .filter(|pid| *pid > 0)
        .map(|pid| Member {
            pid,
            parent: parent_of(pid),
        })
        .collect())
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
