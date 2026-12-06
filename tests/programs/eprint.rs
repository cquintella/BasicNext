// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `EPRINT` (language/0.7/console.md, "Stream macros"): the `PRINT`
//! rendering written to standard error, after what `PRINT` wrote before it,
//! the same on `bni` and `bnc`.

use super::support::{ProcessOutput, TestDir, bnc, bni, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);

const PROGRAM: &str = "FUNCTION Start() AS VOID
    PRINT \"a\"
    EPRINT \"b\", 1, TRUE
    PRINT \"c\"
    EPRINT
    IF TRUE THEN EPRINT 2.5
END FUNCTION
";

const STDOUT: &str = "a\nc\n";
const STDERR: &str = "b 1 TRUE\n\n2.5\n";
/// Both streams into one file: the program's order.
const MERGED: &str = "a\nb 1 TRUE\nc\n\n2.5\n";

fn source(directory: &TestDir) -> PathBuf {
    let path = directory.join("eprint.bn");
    fs::write(&path, PROGRAM).expect("write source");
    path
}

fn artifact(directory: &TestDir, path: &Path) -> PathBuf {
    let artifact = directory.join(format!("eprint{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(path)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(
        built.status.success(),
        "bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    artifact
}

/// `bni run <path>` and the compiled program, each as a command.
fn commands(directory: &TestDir) -> [(&'static str, Command); 2] {
    let path = source(directory);
    let mut interpreted = bni();
    interpreted.arg("run").arg(&path);
    let compiled = Command::new(artifact(directory, &path));
    [("bni", interpreted), ("bnc", compiled)]
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn eprint_writes_standard_error_only_on_both_backends() {
    let directory = TestDir::new("eprint-streams").expect("directory");
    for (backend, mut command) in commands(&directory) {
        let output: ProcessOutput = run(&mut command, None, TIMEOUT).expect("run");
        assert!(
            output.status.success(),
            "{backend}: {}",
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout), STDOUT, "{backend} stdout");
        assert_eq!(text(&output.stderr), STDERR, "{backend} stderr");
    }
}

#[test]
fn eprint_comes_after_the_earlier_print_output() {
    let directory = TestDir::new("eprint-order").expect("directory");
    for (backend, mut command) in commands(&directory) {
        let merged = directory.join(format!("{backend}.txt"));
        let file = fs::File::create(&merged).expect("create merged output");
        let status = command
            .stdin(Stdio::null())
            .stdout(file.try_clone().expect("clone merged output"))
            .stderr(file)
            .status()
            .expect("run");
        assert!(status.success(), "{backend}");
        assert_eq!(
            fs::read_to_string(&merged).expect("read merged output"),
            MERGED,
            "{backend}"
        );
    }
}

/// `bni check` of `text`: whether it passes.
fn checks(directory: &TestDir, name: &str, text: &str) -> bool {
    let path = directory.join(name);
    fs::write(&path, text).expect("write source");
    run(bni().arg("check").arg(&path), None, TIMEOUT)
        .expect("run bni check")
        .status
        .success()
}

#[test]
fn eprint_is_a_reserved_word_in_exact_uppercase() {
    let directory = TestDir::new("eprint-reserved").expect("directory");
    assert!(!checks(
        &directory,
        "upper.bn",
        "FUNCTION Start() AS VOID\n    LET EPRINT AS INTEGER = 1\nEND FUNCTION\n",
    ));
    assert!(checks(
        &directory,
        "lower.bn",
        "FUNCTION Start() AS VOID\n    LET eprint AS INTEGER = 1\n    PRINT eprint\nEND FUNCTION\n",
    ));
}

#[test]
fn a_session_turn_fills_stderr_with_eprint() {
    let request = r#"{"action":"submit","source":"PRINT \"a\"\nEPRINT \"b\", 2"}"#;
    let output = run(
        bni().args(["eval", "--session", "--format", "json"]),
        Some(format!("{request}\n").as_bytes()),
        TIMEOUT,
    )
    .expect("run bni eval --session");
    let answer: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON answer");
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["stdout"], "a\n", "{answer}");
    assert_eq!(answer["stderr"], "b 2\n", "{answer}");
}

const TASK_PROGRAM: &str = "ASYNC FUNCTION Work() AS INTEGER OR Error
    PRINT \"task out\"
    EPRINT \"task err\"
    PRINT \"task more\"
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    PRINT \"main out\"
    LET t AS Task OR Error = ASYNC Work()
    IF t IS Error THEN
        RETURN
    END IF
    LET r AS INTEGER OR Error = AWAIT t(60000)
    IF r IS Error THEN
        RETURN
    END IF
    PRINT \"done\"
END FUNCTION
";

/// Within one task, `EPRINT` still comes after what that task printed
/// before it (console.md), however the task's output reaches the caller.
#[test]
fn eprint_in_a_task_comes_after_the_task_print_output() {
    let directory = TestDir::new("eprint-task").expect("directory");
    let path = directory.join("task.bn");
    fs::write(&path, TASK_PROGRAM).expect("write source");
    let mut interpreted = bni();
    interpreted.arg("run").arg(&path);
    let compiled = Command::new(artifact(&directory, &path));
    for (backend, mut command) in [("bni", interpreted), ("bnc", compiled)] {
        let merged = directory.join(format!("{backend}-task.txt"));
        let file = fs::File::create(&merged).expect("create merged output");
        let status = command
            .stdin(Stdio::null())
            .stdout(file.try_clone().expect("clone merged output"))
            .stderr(file)
            .status()
            .expect("run");
        assert!(status.success(), "{backend}");
        assert_eq!(
            fs::read_to_string(&merged).expect("read merged output"),
            "main out\ntask out\ntask err\ntask more\ndone\n",
            "{backend}"
        );
    }
}
