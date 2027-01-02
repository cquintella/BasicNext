// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A program written and started at once runs, while other threads of the
//! process start programs of their own.

#![cfg(unix)]
#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests and test helpers"
)]

use bn_host_exec::Policy;
use bn_os_process::OsProcessControl;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[path = "../../../tests/support/test_directory.rs"]
mod test_directory;

use test_directory::TestDirectory;

const COPIES: usize = 200;
const WRITERS: usize = 4;
const STARTERS: usize = 4;
const ANY_PROGRAM: &str = "/bin/echo";

fn echo(program: &str) -> Result<String, String> {
    let policy = Policy {
        allowed: true,
        folder: None,
        timeout: Duration::from_secs(30),
        capture_limit: 64,
    };
    bn_host_exec::run(program, &["done"], &policy, &OsProcessControl)
        .map(|output| output.stdout)
        .map_err(|failure| format!("{} {}", failure.code, failure.cause()))
}

#[test]
fn a_program_copied_and_started_at_once_always_runs() {
    let directory = TestDirectory::new("fresh-program");
    let finished = AtomicBool::new(false);
    let failures: Vec<String> = std::thread::scope(|scope| {
        for _ in 0..STARTERS {
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    assert_eq!(echo(ANY_PROGRAM).as_deref(), Ok("done\n"));
                }
            });
        }
        let writers: Vec<_> = (0..WRITERS)
            .map(|writer| {
                let directory = &directory;
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for copy in 0..COPIES / WRITERS {
                        let program = directory.join(&format!("program-{writer}-{copy}"));
                        std::fs::copy(ANY_PROGRAM, &program).expect("copy the program");
                        let result = echo(program.to_str().expect("UTF-8 path"));
                        failures.extend(result.err());
                    }
                    failures
                })
            })
            .collect();
        let results: Vec<_> = writers
            .into_iter()
            .map(std::thread::ScopedJoinHandle::join)
            .collect();
        finished.store(true, Ordering::Relaxed);
        results
            .into_iter()
            .flat_map(|result| result.expect("writer thread"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} failed: {failures:#?}",
        failures.len()
    );
}

/// Linux refuses to run a file that is open for writing; the wait for it ends.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_stays_open_for_writing_is_refused() {
    let directory = TestDirectory::new("busy-program");
    let program = directory.join("program");
    std::fs::copy(ANY_PROGRAM, &program).expect("copy the program");
    let writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&program)
        .expect("open the program for writing");
    let failure = echo(program.to_str().expect("UTF-8 path")).expect_err("a busy program");
    assert!(
        failure.starts_with(&bn_host_exec::SPAWN_FAILED.to_string()),
        "{failure}"
    );
    drop(writer);
    assert_eq!(
        echo(program.to_str().expect("UTF-8 path")).as_deref(),
        Ok("done\n")
    );
}
