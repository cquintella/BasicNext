// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Programs started at once from several threads share no pipe: one that ends
//! is never reported as if a process it started kept its output open.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests and test helpers"
)]

use bn_host_exec::Policy;
use bn_os_process::OsProcessControl;
use std::sync::Barrier;
use std::time::Duration;

const PROGRAMS: usize = 200;
const CAPTURE_LIMIT: usize = 64;
/// Every second program lives this long: longer than the timeout of the others,
/// so a pipe end it got by accident is still open when their time is over.
const LONG_LIFE_SECONDS: &str = "4";
const SHORT_TIMEOUT: Duration = Duration::from_secs(3);
const LONG_TIMEOUT: Duration = Duration::from_secs(30);

fn run(program: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    let policy = Policy {
        allowed: true,
        folder: None,
        timeout,
        capture_limit: CAPTURE_LIMIT,
    };
    bn_host_exec::run(program, args, &policy, &OsProcessControl)
        .map(|output| output.stdout)
        .map_err(|failure| format!("{program}: {} {}", failure.code, failure.cause()))
}

#[test]
fn two_hundred_programs_at_once_never_hold_the_pipes_of_another() {
    let start = Barrier::new(PROGRAMS);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..PROGRAMS)
            .map(|program| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    if program % 2 == 0 {
                        return run("/bin/sleep", &[LONG_LIFE_SECONDS], LONG_TIMEOUT).err();
                    }
                    match run("/bin/echo", &["done"], SHORT_TIMEOUT) {
                        Ok(output) => (output != "done\n").then_some(output),
                        Err(failure) => Some(failure),
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().expect("worker thread"))
            .collect()
    });
    assert!(failures.is_empty(), "{failures:#?}");
}
