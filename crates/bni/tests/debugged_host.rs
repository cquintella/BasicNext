// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bni dap` gives a program the host `bni run` gives it: the HOST runtime
//! configuration is read before `Start` (language/0.7/0.7.md).

#![allow(
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "../../bn_dap/tests/support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;
use dap_client::{Client, TestDirectory};
use std::path::Path;
use std::process::{Command, Stdio};

const PROGRAM: &str = r#"IMPORT HOST.FileSystem AS FS
FUNCTION Start() AS VOID
    LET found AS BOOLEAN OR Error = FS.Exists("main.bn")
    PRINT found
END FUNCTION
"#;

/// What a run writes to its two streams, and its status.
type Outcome = (String, String, i64);

/// `bni`, in `directory` and under the configuration in it.
fn configured(directory: &Path, command: &str) -> Command {
    let mut bni = Command::new(env!("CARGO_BIN_EXE_bni"));
    bni.arg(command)
        .current_dir(directory)
        .env("BN_HOST_CONFIG", directory.join("host.toml"));
    bni
}

fn run(directory: &Path, program: &Path) -> Outcome {
    let run = configured(directory, "run")
        .arg(program)
        .output()
        .expect("run bni");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    let status = run.status.code().expect("a status");
    (text(run.stdout), text(run.stderr), i64::from(status))
}

fn debug(directory: &Path, program: &Path) -> Outcome {
    let mut process = configured(directory, "dap")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start bni dap");
    let mut client = Client::of_process(&mut process);
    client.launch(program, false, &[]);
    let mut outcome = Outcome::default();
    loop {
        // The program may end before the last answer of the launch.
        let kept = client.events.pop_front();
        let event = kept.unwrap_or_else(|| client.next_message());
        let body = &event["body"];
        match event["event"].as_str() {
            Some("output") => {
                let text = body["output"].as_str().expect("a text");
                match body["category"].as_str() {
                    Some("stdout") => outcome.0.push_str(text),
                    _ => outcome.1.push_str(text),
                }
            }
            Some("exited") => outcome.2 = body["exitCode"].as_i64().expect("a status"),
            Some("terminated") => break,
            _ => {}
        }
    }
    drop(client);
    process.wait().expect("the adapter ends with its input");
    outcome
}

/// Both ways of running [`PROGRAM`] under `configuration`, which agree.
fn outcome(configuration: &str) -> Outcome {
    let directory = TestDirectory::new("debugged-host");
    let program = directory.write("main.bn", PROGRAM);
    directory.write("host.toml", configuration);
    let folder = program.parent().expect("the folder");
    let ran = run(folder, &program);
    assert_eq!(debug(folder, &program), ran, "bni dap and bni run");
    ran
}

#[test]
fn a_debugged_program_has_the_configured_policy() {
    assert_eq!(outcome("").0, "TRUE\n");
    let (denied, _, status) = outcome("[host.filesystem]\nmode = \"deny\"\n");
    assert_ne!(denied, "TRUE\n", "the policy denies the access");
    assert_eq!(status, 0);
}

#[test]
fn a_debugged_program_does_not_start_under_an_invalid_configuration() {
    let (printed, told, status) = outcome("[host.filesystem]\nmode = \"sometimes\"\n");
    assert_eq!((printed.as_str(), status), ("", 2));
    assert!(told.contains("CONFIG_INVALID"), "{told}");
}

/// The debugged program runs in the adapter: what its `HOST.Exec.Run` still runs
/// ends when the adapter does, after the program ended.
#[cfg(unix)]
#[test]
fn exec_children_end_with_the_debugger() {
    use std::time::{Duration, Instant};
    const LIMIT: Duration = Duration::from_secs(6);
    const QUIET: Duration = Duration::from_secs(1);
    const PROGRAM: &str = r#"IMPORT HOST.Exec AS Exec
IMPORT HOST.FileSystem AS FS
FUNCTION Work() AS INTEGER OR Error
    LET args AS STRING[2]
    args[0] = "-c"
    args[1] = "i=0; while [ $i -lt 400 ]; do i=$((i+1)); echo $i > beat; sleep 0.05; done"
    LET done AS Exec.Result OR Error = Exec.Run("/bin/sh", args)
    IF done IS Error THEN
        RETURN done
    END IF
    RETURN 0
END FUNCTION
FUNCTION Start() AS VOID
    LET work AS Task OR Error = ASYNC(Work)
    LET waiting AS BOOLEAN = work IS Task
    WHILE waiting
        LET found AS BOOLEAN OR Error = FS.Exists("beat")
        IF found IS BOOLEAN THEN
            waiting = NOT found
        END IF
    END WHILE
END FUNCTION
"#;
    let directory = TestDirectory::new("debugged-exec");
    let program = directory.write("main.bn", PROGRAM);
    directory.write("host.toml", "");
    let (_, errors, status) = debug(program.parent().expect("directory"), &program);
    assert_eq!((errors.as_str(), status), ("", 0));
    let beat = program.with_file_name("beat");
    let (started, mut since) = (Instant::now(), Instant::now());
    let mut last = std::fs::read_to_string(&beat).expect("the child ran");
    while since.elapsed() < QUIET {
        assert!(started.elapsed() < LIMIT, "the child outlived the debugger");
        std::thread::sleep(Duration::from_millis(20));
        let now = std::fs::read_to_string(&beat).expect("beat");
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}
