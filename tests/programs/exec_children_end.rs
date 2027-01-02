// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The end of a program ends what its `HOST.Exec.Run` still runs, with the
//! processes that one started, however the program ends; an `AWAIT` that runs
//! past its timeout ends nothing (`host-exec.md`, "The process tree").

use super::support::{TestDir, bnc, bni, bnr, run, workspace_root};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PROGRAM: &str = "tests/host/exec_children_end.bn";
const LIMIT: Duration = Duration::from_secs(30);
/// A process that writes its file every 50 ms or less and writes nothing for
/// this long has ended.
const QUIET: Duration = Duration::from_secs(1);
/// The processes end by themselves after 20 s, so an end within this limit is the
/// program's work.
const END_LIMIT: Duration = Duration::from_secs(6);
const POLL: Duration = Duration::from_millis(20);

fn wait_for(what: &str, condition: impl FnMut() -> bool) {
    wait_within(LIMIT, what, condition);
}

fn wait_within(limit: Duration, what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !condition() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(POLL);
    }
}

/// The files of one case: a child and its own child write theirs while they live.
struct Case {
    directory: TestDir,
    label: String,
    beats: [PathBuf; 2],
}

impl Case {
    fn new(label: String) -> Self {
        let directory = TestDir::new("exec-children-end").expect("directory");
        let beats = [directory.join("child"), directory.join("grandchild")];
        Self {
            directory,
            label,
            beats,
        }
    }

    /// The arguments of the program: how it ends, its two files, and the call.
    fn arguments(&self, how: &str, helper: &Path) -> Vec<String> {
        let text = |path: &Path| path.to_str().expect("UTF-8 path").to_owned();
        let [child, grandchild] = [text(&self.beats[0]), text(&self.beats[1])];
        let files = ["waited", "go"].map(|name| text(&self.directory.join(name)));
        let call = if cfg!(windows) {
            [
                text(helper),
                "tree".into(),
                child,
                grandchild,
                text(helper),
                String::new(),
            ]
        } else {
            let script = "\"$0\" beat \"$1\" & \"$0\" beat \"$2\"; wait";
            [
                "/bin/sh".into(),
                "-c".into(),
                script.into(),
                text(helper),
                child,
                grandchild,
            ]
        };
        let mut arguments = vec![how.to_owned()];
        arguments.extend(files);
        arguments.extend(call);
        arguments
    }

    fn assert_both_live(&self) {
        for beat in &self.beats {
            let name = beat.display();
            wait_for(&format!("{}: {name} never started", self.label), || {
                beat.exists()
            });
            let before = fs::read_to_string(beat).unwrap_or_default();
            wait_for(&format!("{}: {name} ended too early", self.label), || {
                fs::read_to_string(beat).is_ok_and(|now| !now.is_empty() && now != before)
            });
        }
    }

    fn assert_both_ended(&self) {
        for beat in &self.beats {
            let name = beat.display();
            let mut last = fs::read_to_string(beat).expect("beat");
            let mut since = Instant::now();
            wait_within(
                END_LIMIT,
                &format!("{}: {name} outlived the program", self.label),
                || {
                    let now = fs::read_to_string(beat).expect("beat");
                    if now != last {
                        last = now;
                        since = Instant::now();
                    }
                    since.elapsed() >= QUIET
                },
            );
        }
    }

    /// Waits for the timed-out `AWAIT`, checks that the processes go on, and
    /// lets the program end.
    fn release(&self) {
        let waited = self.directory.join("waited");
        wait_for(&format!("{}: no AWAIT", self.label), || {
            fs::read_to_string(&waited).is_ok_and(|code| code == "2")
        });
        self.assert_both_live();
        fs::write(self.directory.join("go"), "").expect("go");
    }
}

fn status_of(mut program: Child, label: &str) -> Option<i32> {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(status) = program.try_wait().expect("status") {
            return status.code();
        }
        if Instant::now() >= deadline {
            let _ = program.kill();
            let _ = program.wait();
            panic!("{label}: the program did not end");
        }
        thread::sleep(POLL);
    }
}

fn compile(directory: &TestDir, name: &str, options: &[&str]) -> PathBuf {
    let artifact = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let mut build = bnc();
    build.args(options).arg(workspace_root().join(PROGRAM));
    let output = run(build.arg("-o").arg(&artifact), None, LIMIT).expect("run bnc");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    artifact
}

#[test]
fn exec_children_end_with_the_program_in_every_mode() {
    let build = TestDir::new("exec-children-build").expect("directory");
    let native = compile(&build, "static", &[]);
    let dynamic = compile(&build, "dynamic", &["--dynamic-libraries"]);
    let source = workspace_root().join(PROGRAM);
    let interpreted = || {
        let mut command = bni();
        command.arg("run").arg(&source).arg("--");
        command
    };
    thread::scope(|cases| {
        for (how, status) in [("return", 0), ("stop", 3), ("error", 1)] {
            for (mode, mut command) in [
                ("bni", interpreted()),
                ("static", Command::new(&native)),
                ("dynamic", Command::new(&dynamic)),
            ] {
                let helper = &native;
                cases.spawn(move || {
                    let case = Case::new(format!("{mode}, {how}"));
                    let program = command
                        .args(case.arguments(how, helper))
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .expect("start the program");
                    case.release();
                    let ended = status_of(program, &case.label);
                    assert_eq!(ended, Some(status), "{}", case.label);
                    case.assert_both_ended();
                });
            }
        }
    });
}

/// The process of a session is the program of its turns: a task goes on from one
/// turn to the next, and the end of the session ends it.
#[test]
fn exec_children_end_with_the_session() {
    let build = TestDir::new("exec-children-session").expect("directory");
    let native = compile(&build, "static", &[]);
    let case = Case::new("bnr".into());
    let arguments = case.arguments("return", &native);
    let quoted = |text: &String| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    let mut turns = String::from(
        "IMPORT HOST.Exec AS Exec\nFUNCTION Work() AS INTEGER OR Error\n    LET args AS STRING[5]\n",
    );
    for (index, argument) in arguments[4..].iter().enumerate() {
        writeln!(turns, "    args[{index}] = {}", quoted(argument)).expect("a text");
    }
    write!(
        turns,
        "    LET done AS Exec.Result OR Error = Exec.Run({}, args)\n    RETURN 0\nEND FUNCTION\n",
        quoted(&arguments[3])
    )
    .expect("a text");
    turns += "LET work AS Task OR Error = ASYNC(Work)\nPRINT 1\n";
    let mut session = bnr()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the session");
    let mut input = session.stdin.take().expect("input");
    input.write_all(turns.as_bytes()).expect("the turns");
    input.flush().expect("the turns");
    case.assert_both_live();
    drop(input);
    assert_eq!(status_of(session, "bnr"), Some(0));
    case.assert_both_ended();
}
