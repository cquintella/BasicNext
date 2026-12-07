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

/// Both streams of `program` into one file, per backend.
/// Both backends.
const BOTH: &[&str] = &["bni", "bnc"];

/// `backends`: which of `bni` and `bnc` run.
fn merged_runs(
    directory: &TestDir,
    name: &str,
    program: &str,
    backends: &[&str],
) -> Vec<(&'static str, String)> {
    merged_runs_ending(directory, name, program, backends, true)
}

/// `succeeds`: whether each run must exit successfully or must fail.
fn merged_runs_ending(
    directory: &TestDir,
    name: &str,
    program: &str,
    backends: &[&str],
    succeeds: bool,
) -> Vec<(&'static str, String)> {
    let path = directory.join(format!("{name}.bn"));
    fs::write(&path, program).expect("write source");
    let mut interpreted = bni();
    interpreted.arg("run").arg(&path);
    let compiled = Command::new(artifact(directory, &path));
    let mut runs = Vec::new();
    for (backend, mut command) in [("bni", interpreted), ("bnc", compiled)] {
        if backends.iter().all(|only| *only != backend) {
            continue;
        }
        let merged = directory.join(format!("{backend}-{name}.txt"));
        let file = fs::File::create(&merged).expect("create merged output");
        let status = command
            .stdin(Stdio::null())
            .stdout(file.try_clone().expect("clone merged output"))
            .stderr(file)
            .status()
            .expect("run");
        assert_eq!(status.success(), succeeds, "{backend}");
        runs.push((
            backend,
            fs::read_to_string(&merged).expect("read merged output"),
        ));
    }
    runs
}

const NESTED_PROGRAM: &str = "ASYNC FUNCTION Inner() AS INTEGER OR Error
    PRINT \"inner out\"
    EPRINT \"inner err\"
    RETURN 1
END FUNCTION

ASYNC FUNCTION Outer() AS INTEGER OR Error
    PRINT \"outer before\"
    LET t AS Task OR Error = ASYNC Inner()
    IF t IS Error THEN
        RETURN 0
    END IF
    LET r AS INTEGER OR Error = AWAIT t(60000)
    IF r IS Error THEN
        RETURN 0
    END IF
    EPRINT \"outer after\"
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC Outer()
    IF t IS Error THEN
        RETURN
    END IF
    LET r AS INTEGER OR Error = AWAIT t(60000)
    IF r IS Error THEN
        RETURN
    END IF
    PRINT \"main\"
END FUNCTION
";

/// A task awaited inside a task: its output joins the outer task's output
/// in order, `EPRINT` included.
#[test]
fn a_nested_task_output_joins_the_outer_task_in_order() {
    let directory = TestDir::new("eprint-nested").expect("directory");
    for (backend, merged) in merged_runs(&directory, "nested", NESTED_PROGRAM, BOTH) {
        assert_eq!(
            merged, "outer before\ninner out\ninner err\nouter after\nmain\n",
            "{backend}"
        );
    }
}

/// The task signals with the file `{flag}` once it has written; `Start`
/// waits for it, then a little longer, and ends without an `AWAIT`.
const UNAWAITED_PROGRAM: &str = "IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Work(flag AS STRING) AS INTEGER OR Error
    PRINT \"task out\"
    EPRINT \"task err\"
    LET file AS FS.File OR Error = FS.Open(flag, FS.WRITE)
    IF file IS Error THEN
        RETURN 0
    END IF
    LET closed AS VOID OR Error = file.Close()
    IF closed IS Error THEN
        RETURN 0
    END IF
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC Work(\"{flag}\")
    IF t IS Error THEN
        RETURN
    END IF
    LET seen AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 2000000
        LET there AS BOOLEAN OR Error = FS.Exists(\"{flag}\")
        IF there IS BOOLEAN THEN
            IF there THEN
                seen = seen + 1
            END IF
        END IF
        IF seen >= 20000 THEN
            EXIT FOR
        END IF
    END FOR
    PRINT \"main\", seen
END FUNCTION
";

/// What a finished task wrote is not lost when nothing awaits it: it is
/// forwarded when the program ends.
#[test]
fn a_finished_task_output_is_forwarded_without_an_await() {
    let directory = TestDir::new("eprint-unawaited").expect("directory");
    for backend in BOTH {
        let flag = directory.join(format!("{backend}.flag"));
        // Forward slashes: a BN string literal keeps a backslash as an escape.
        let flag = flag.to_string_lossy().replace('\\', "/");
        let program = UNAWAITED_PROGRAM.replace("{flag}", &flag);
        let runs = merged_runs(&directory, backend, &program, &[backend]);
        let merged = runs
            .iter()
            .find(|(run, _)| run == backend)
            .map(|(_, merged)| merged)
            .expect("a run per backend");
        assert!(
            merged.contains("task out\ntask err\n"),
            "{backend}: {merged}"
        );
        assert!(merged.contains("main 20000\n"), "{backend}: {merged}");
    }
}

const LOUD_TASK_PROGRAM: &str = "ASYNC FUNCTION Loud() AS INTEGER OR Error
    LET wide AS STRING = \"x\"
    FOR i AS INTEGER = 1 TO 10
        wide = wide + wide
    END FOR
    FOR i AS INTEGER = 1 TO 300
        PRINT wide
    END FOR
    EPRINT \"last\"
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC Loud()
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

/// A task's held output keeps at most its last 256 KiB, dropping whole
/// lines first; one line on standard error says how many bytes were dropped
/// (0.7.md, "Isolation and conformance"). 300 lines of 1025 bytes and
/// `last`: 255 lines fit, the 45 oldest (46125 bytes) are dropped.
#[test]
fn a_task_keeps_its_last_256_kib_on_both_backends() {
    let directory = TestDir::new("eprint-tail").expect("directory");
    let wide = "x".repeat(1024);
    for (backend, merged) in merged_runs(&directory, "tail", LOUD_TASK_PROGRAM, BOTH) {
        let lines: Vec<&str> = merged.lines().collect();
        assert_eq!(lines.len(), 258, "{backend}");
        assert!(lines[0].starts_with("46125 "), "{backend}: {}", lines[0]);
        assert!(lines[1..256].iter().all(|line| *line == wide), "{backend}");
        assert_eq!(lines[256], "last", "{backend}");
        assert_eq!(lines[257], "done", "{backend}");
    }
}

/// A session turn's `"stdout"` keeps at most its last 256 KiB after the line
/// that says how many bytes were dropped.
#[test]
fn a_session_turn_keeps_its_last_256_kib() {
    let request = r#"{"action":"submit","source":"LET wide AS STRING = \"x\"\nFOR i AS INTEGER = 1 TO 10\nwide = wide + wide\nEND FOR\nFOR i AS INTEGER = 1 TO 300\nPRINT wide\nEND FOR"}"#;
    let output = run(
        bni().args(["eval", "--session", "--format", "json"]),
        Some(format!("{request}\n").as_bytes()),
        TIMEOUT,
    )
    .expect("run bni eval --session");
    let answer: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON answer");
    let stdout = answer["stdout"].as_str().expect("stdout text");
    let lines: Vec<&str> = stdout.lines().collect();
    // The notice and 255 lines: the 45 oldest (46125 bytes) are dropped.
    assert_eq!(lines.len(), 256, "{}", lines.len());
    assert!(lines[0].starts_with("46125 "), "{}", lines[0]);
    assert!(lines[1..].iter().all(|line| line.len() == 1024));
}

/// Two finished tasks, each below the bound, waiting together: their
/// output keeps at most its last 256 KiB in total (0.7.md, "Isolation and
/// conformance"). 300 lines of 1025 bytes: 255 fit, the 45 oldest (46125
/// bytes) are dropped.
const FINISHED_TOGETHER_PROGRAM: &str = "IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Loud(flag AS STRING) AS INTEGER OR Error
    LET wide AS STRING = \"x\"
    FOR i AS INTEGER = 1 TO 10
        wide = wide + wide
    END FOR
    FOR i AS INTEGER = 1 TO 150
        PRINT wide
    END FOR
    LET file AS FS.File OR Error = FS.Open(flag, FS.WRITE)
    IF file IS Error THEN
        RETURN 0
    END IF
    LET closed AS VOID OR Error = file.Close()
    IF closed IS Error THEN
        RETURN 0
    END IF
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET a AS Task OR Error = ASYNC Loud(\"{flag}.a\")
    LET b AS Task OR Error = ASYNC Loud(\"{flag}.b\")
    LET seen AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 2000000
        LET there AS BOOLEAN OR Error = FS.Exists(\"{flag}.a\")
        LET also AS BOOLEAN OR Error = FS.Exists(\"{flag}.b\")
        IF there IS BOOLEAN AND also IS BOOLEAN THEN
            IF there AND also THEN
                seen = seen + 1
            END IF
        END IF
        IF seen >= 20000 THEN
            EXIT FOR
        END IF
    END FOR
    IF a IS Error OR b IS Error THEN
        RETURN
    END IF
    LET ra AS INTEGER OR Error = AWAIT a(60000)
    LET rb AS INTEGER OR Error = AWAIT b(60000)
    IF ra IS Error OR rb IS Error THEN
        RETURN
    END IF
    PRINT \"done\", seen
END FUNCTION
";

#[test]
fn finished_tasks_keep_their_last_256_kib_in_total() {
    let directory = TestDir::new("eprint-finished-total").expect("directory");
    let wide = "x".repeat(1024);
    for backend in BOTH {
        let flag = directory.join(format!("{backend}.flag"));
        let flag = flag.to_string_lossy().replace('\\', "/");
        let program = FINISHED_TOGETHER_PROGRAM.replace("{flag}", &flag);
        for (run, merged) in merged_runs(&directory, backend, &program, &[backend]) {
            let lines: Vec<&str> = merged.lines().collect();
            assert_eq!(lines.len(), 257, "{run}");
            assert!(lines[0].starts_with("46125 "), "{run}: {}", lines[0]);
            assert!(lines[1..256].iter().all(|line| *line == wide), "{run}");
            assert_eq!(lines[256], "done 20000", "{run}");
        }
    }
}

/// A failed `Start` still forwards what finished tasks wrote, before the
/// error report, on both backends.
const FAILED_START_PROGRAM: &str = "IMPORT HOST.FileSystem AS FS

ASYNC FUNCTION Work(flag AS STRING) AS INTEGER OR Error
    PRINT \"task out\"
    LET file AS FS.File OR Error = FS.Open(flag, FS.WRITE)
    IF file IS Error THEN
        RETURN 0
    END IF
    LET closed AS VOID OR Error = file.Close()
    IF closed IS Error THEN
        RETURN 0
    END IF
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC Work(\"{flag}\")
    LET seen AS INTEGER = 0
    FOR i AS INTEGER = 1 TO 2000000
        LET there AS BOOLEAN OR Error = FS.Exists(\"{flag}\")
        IF there IS BOOLEAN THEN
            IF there THEN
                seen = seen + 1
            END IF
        END IF
        IF seen >= 20000 THEN
            EXIT FOR
        END IF
    END FOR
    LET zero AS FLOAT = 0.0
    LET value AS FLOAT = zero / zero
    PRINT value AS INTEGER
END FUNCTION
";

#[test]
fn a_failed_start_forwards_finished_task_output_before_the_error() {
    let directory = TestDir::new("eprint-failed-start").expect("directory");
    for backend in BOTH {
        let flag = directory.join(format!("{backend}.flag"));
        let flag = flag.to_string_lossy().replace('\\', "/");
        let program = FAILED_START_PROGRAM.replace("{flag}", &flag);
        for (run, merged) in merged_runs_ending(&directory, backend, &program, &[backend], false) {
            let error = merged.find("INVALID_NUMERIC_CONVERSION");
            let task = merged.find("task out\n");
            assert!(error.is_some() && task.is_some(), "{run}: {merged}");
            assert!(task < error, "{run}: {merged}");
        }
    }
}
