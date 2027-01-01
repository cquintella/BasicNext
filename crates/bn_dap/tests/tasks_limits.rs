// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The limits of the threads of a debugged program (ide-tooling.md,
//! "Threads"): the events a client has not read, and the time a thread is
//! given to come to a statement.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use bn_limits::debug::{THREAD_EVENTS_PENDING, THREAD_STOP_MILLISECONDS};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;
#[path = "support/dap_threads.rs"]
#[allow(dead_code, reason = "each test file uses part of the helpers")]
mod dap_threads;

use dap_client::{Client, MESSAGE_WAIT, TestDirectory};
use dap_threads::{console, leave, stack};

/// The tasks a program begins, one after the other, with two events each.
const TASKS: usize = 2000;
/// How long the count of tasks must stand still to be the last one.
const SETTLED: Duration = Duration::from_millis(1500);

/// Writes one byte to `log` in each of [`TASKS`] tasks.
fn counting(log: &Path) -> String {
    let log = log.to_str().expect("a text path").replace('\\', "\\\\");
    format!(
        "IMPORT HOST.FileSystem AS FS
FUNCTION Mark(n AS INTEGER) AS INTEGER OR Error
    LET file AS FS.File OR Error = FS.Open(\"{log}\", FS.APPEND)
    IF file IS Error THEN
        RETURN file
    END IF
    LET written AS VOID OR Error = file.Write(\"x\")
    LET closed AS VOID OR Error = file.Close()
    RETURN n
END FUNCTION
FUNCTION Start() AS VOID
    FOR i = 1 TO {TASKS}
        LET task AS Task OR Error = ASYNC(Mark, i)
        IF task IS Task THEN
            LET ended AS INTEGER OR Error = AWAIT(task, 60000)
        END IF
    END FOR
END FUNCTION
"
    )
}

fn marks(log: &Path) -> usize {
    let length = std::fs::metadata(log).expect("the log").len();
    usize::try_from(length).expect("a small log")
}

#[test]
fn a_client_that_does_not_read_holds_the_next_thread() {
    let directory = TestDirectory::new("dap-limits-events");
    let log = directory.write("log.txt", "");
    let program = directory.write("main.bn", &counting(&log));
    let (mut client, read) = Client::start_unread();
    client.send("initialize", &json!({"adapterID": "bn"}));
    client.send("launch", &json!({"program": program}));
    client.send("configurationDone", &json!({}));
    let begun = Instant::now();
    let (mut count, mut since) = (0, Instant::now());
    // A machine that stands still for a moment stops the count too: only a count
    // that reached the limit says that the program is held.
    while count * 2 < THREAD_EVENTS_PENDING || since.elapsed() < SETTLED {
        assert!(
            begun.elapsed() < MESSAGE_WAIT,
            "{count} tasks after the wait"
        );
        std::thread::sleep(Duration::from_millis(50));
        let now = marks(&log);
        if now != count {
            (count, since) = (now, Instant::now());
        }
    }
    assert!(count < TASKS, "every task ran with nothing read: {count}");
    read.send(()).expect("the reader");
    client.event("terminated");
    assert_eq!(marks(&log), TASKS, "the threads go on once it reads");
    leave(&mut client);
}

/// `Start` writes to a console nobody reads: it is in no wait and comes to no
/// statement while `Turning` holds the program. Each `PRINT` writes more than the
/// buffers of any system hold, so `Start` stays in one of the first two whatever
/// the speed of the machine (Windows takes one write of any size into an empty
/// buffer); with short lines, each pause gave it time for a few of them only.
#[test]
fn a_thread_that_comes_to_no_statement_shows_its_stack_alone() {
    let source = "FUNCTION Turning(own AS INTEGER) AS INTEGER OR Error
    LET turns AS INTEGER = 0
    WHILE TRUE
        turns = 1 - turns
    END WHILE
    RETURN own
END FUNCTION
FUNCTION Start() AS VOID
    LET task AS Task OR Error = ASYNC(Turning, 5)
    LET line AS STRING = \"0123456789012345678901234567890123456789\"
    FOR doubled AS INTEGER = 1 TO 20
        line = line + line
    END FOR
    WHILE TRUE
        PRINT line
    END WHILE
END FUNCTION
";
    let directory = TestDirectory::new("dap-limits-stop");
    let mut client = Client::start();
    let _unread = console(&mut client, &directory, source);
    let limit = Duration::from_millis(THREAD_STOP_MILLISECONDS);
    let started = Instant::now();
    loop {
        client.request("pause", &json!({"threadId": 1}));
        let stop = client.event("stopped");
        if stop["body"]["threadId"] != 1 {
            let asked = Instant::now();
            let frames = stack(&mut client, 1);
            let took = asked.elapsed();
            if took >= limit {
                assert!(took < limit * 5, "it took {took:?}");
                assert_eq!(frames[0]["name"], "Start");
                let scopes = client.request("scopes", &json!({"frameId": frames[0]["id"]}));
                // A `Start` that was only slow has come to a statement by now, and
                // shows its locals: it was not blocked, so this stop proves nothing.
                if scopes["body"]["scopes"] == json!([]) {
                    break;
                }
            }
        }
        assert!(
            started.elapsed() < MESSAGE_WAIT,
            "Start never shows its stack alone"
        );
        client.request("continue", &json!({"threadId": stop["body"]["threadId"]}));
    }
    leave(&mut client);
}
