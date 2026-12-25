// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The output of a finished task that nothing awaits is written when the
//! program ends (0.7.md, "Isolation and conformance"), also when many more
//! threads than processors run.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/finished_tasks.rs"]
mod finished_tasks;
#[path = "support/mod.rs"]
mod support;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use support::{TestDir, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(60);
const RUNS: usize = 200;
/// Programs that run at once, each with 8 threads that never rest.
const AT_ONCE: usize = 12;

const PROGRAM: &str = r#"IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Work() AS INTEGER OR Error
    PRINT "task out"
    EPRINT "task err"
    RETURN 1
END FUNCTION
{hold}
FUNCTION Start() AS VOID
    LET work AS Task OR Error = ASYNC Work()
    IF work IS Error THEN
        RETURN
    END IF
{wait}
    PRINT "main"
END FUNCTION
"#;

/// Runs `command(run)` for every run, each in a directory of its own.
fn check_every_run(directory: &TestDir, backend: &str, command: impl Fn() -> Command + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= RUNS {
                        return;
                    }
                    let own = directory.join(format!("{backend}-{index}"));
                    std::fs::create_dir(&own).expect("a directory for the run");
                    let output =
                        run(command().current_dir(&own), None, TIMEOUT).expect("run the program");
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    assert!(output.status.success(), "{backend} {index}: {stderr}");
                    assert_eq!(stdout, "main\ntask out\n", "{backend} {index}");
                    assert_eq!(stderr, "task err\n", "{backend} {index}");
                }
            });
        }
    });
}

fn source(directory: &TestDir) -> std::path::PathBuf {
    let path = directory.join("program.bn");
    std::fs::write(&path, finished_tasks::program(PROGRAM, "started")).expect("write source");
    path
}

fn compiled(directory: &TestDir, source: &Path) -> std::path::PathBuf {
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = run(bnc().arg(source).arg("-o").arg(&artifact), None, TIMEOUT).expect("run bnc");
    assert!(
        built.status.success(),
        "bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    artifact
}

#[test]
fn a_finished_task_output_is_never_lost_on_bni() {
    let directory = TestDir::new("task-output-bni").expect("directory");
    let source = source(&directory);
    check_every_run(&directory, "bni", || {
        let mut command = bni();
        command.arg("run").arg(&source);
        command
    });
}

#[test]
fn a_finished_task_output_is_never_lost_on_bnc() {
    let directory = TestDir::new("task-output-bnc").expect("directory");
    let artifact = compiled(&directory, &source(&directory));
    check_every_run(&directory, "bnc", || Command::new(&artifact));
}
