// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A program started by `HOST.Exec` holds its three standard streams and no
//! connection or pipe of the program that started it, also when other threads
//! create them at that moment.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic, reason = "integration test")]

use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bn_host_exec::Policy;
use bn_os_process::OsProcessControl;

const PROGRAMS: usize = 200;
const CREATORS: usize = 4;

/// The descriptors a started program finds open: its streams and what `ls`
/// itself opens to read the list.
fn descriptors_of_a_program() -> String {
    let policy = Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(30),
        capture_limit: 4096,
    };
    bn_host_exec::run("/bin/ls", &["/dev/fd"], &policy, &OsProcessControl)
        .unwrap_or_else(|failure| panic!("{} {}", failure.code, failure.cause()))
        .stdout
}

#[test]
fn a_started_program_holds_only_its_three_streams() {
    // Nothing else runs yet, so nothing can be inherited.
    let alone = descriptors_of_a_program();
    let done = AtomicBool::new(false);
    let created = AtomicUsize::new(0);
    let others: Vec<String> = std::thread::scope(|scope| {
        for _ in 0..CREATORS {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    // The system refuses some at this pace: nothing to inherit then.
                    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
                    let pair = UnixStream::pair();
                    if listener.is_ok() && pair.is_ok() {
                        created.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        let others = (0..PROGRAMS)
            .map(|_| descriptors_of_a_program())
            .filter(|found| *found != alone)
            .collect();
        done.store(true, Ordering::Release);
        others
    });
    let created = created.into_inner();
    assert!(
        created > PROGRAMS,
        "only {created} sockets were created meanwhile"
    );
    assert!(
        others.is_empty(),
        "{} of {PROGRAMS} programs hold more than {alone:?}, the first: {:?}",
        others.len(),
        others.first()
    );
}
