// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The end of a task (0.7.md, "Isolation and conformance"): every object its
//! copy still holds, through a `STATIC` field or a cycle, ceases to exist with
//! no `DESTRUCTOR`, and its storage is reclaimed with all it owns.

use super::parity_regressions::run_inline_arc_parity;

/// `Fill` leaves about 25 KB in `STATIC` fields of every shape, in the fields of
/// the objects they hold, and in two objects that hold each other.
const FILL: &str = r#"
STRUCT Card
    title AS STRING
    lines AS STRING[2]
    marks AS INTEGER[3]
END STRUCT

CLASS Node
    PUBLIC text AS STRING
    PUBLIC next AS Node OR NULL = NULL
    PUBLIC tags AS STRING[2]
    PUBLIC card AS Card
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.text = text
        SELF.next = NULL
        SELF.tags[0] = text + "t"
        SELF.card.title = text + "c"
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "destroyed", SELF.text
    END FUNCTION
END CLASS

CLASS Leaf EXTENDS Node
    PUBLIC note AS STRING OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SUPER(text)
        SELF.note = text + "n"
    END FUNCTION
END CLASS

CLASS S
    PUBLIC STATIC text AS STRING = ""
    PUBLIC STATIC maybe AS STRING OR NULL = NULL
    PUBLIC STATIC names AS STRING[3]
    PUBLIC STATIC grid AS STRING[2][2] = [["", ""], ["", ""]]
    PUBLIC STATIC node AS Node OR NULL = NULL
    PUBLIC STATIC card AS Card = ["", ["", ""], [0, 0, 0]]
    PUBLIC STATIC failure AS INTEGER OR Error = 0
END CLASS

ASYNC FUNCTION Fill(n AS INTEGER) AS INTEGER OR Error
    LET text AS STRING = STR(n) + "0123456789"
    FOR k AS INTEGER = 1 TO 8
        text = text + text
    END FOR
    S.text = text + "a"
    S.maybe = text + "b"
    S.names[1] = text + "c"
    S.grid = [["x", text + "d"], [text + "D", ""]]
    LET one AS Leaf = NEW Leaf(text + "e")
    LET two AS Node = NEW Node(text + "f")
    one.next = two
    two.next = one
    S.node = NEW Node(text + "g")
    S.card.title = text + "h"
    S.card.lines[1] = text + "i"
    S.card.marks[2] = n
    S.failure = NEW Error("App", 7, "Fill", text + "j", text + "k")
    RETURN LEN(S.text)
END FUNCTION

"#;

fn program(tasks: usize) -> String {
    format!(
        r#"{FILL}
FUNCTION Start() AS VOID
    LET total AS INTEGER = 0
    FOR n AS INTEGER = 1 TO {tasks}
        LET task AS Task OR Error = ASYNC(Fill, n % 10)
        IF task IS Error THEN
            STOP 1
        END IF
        LET length AS INTEGER OR Error = AWAIT(task, 20000)
        IF length IS Error THEN
            PRINT length.Message, length.Cause
            STOP 2
        END IF
        total = total + length
    END FOR
    PRINT total, S.card.marks[2], S.text = "", S.names[1] = "", S.node IS NULL
END FUNCTION
"#
    )
}

#[test]
fn a_task_leaves_nothing_behind_and_runs_no_destructor() {
    for (mode, output) in run_inline_arc_parity("copy-end", &program(20)) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stdout, "56340 0 TRUE TRUE TRUE\n", "{mode}: {stderr}");
        assert_eq!(output.status.code(), Some(0), "{mode}");
    }
}

/// Read from the system's `time -l`, which only macOS has.
#[cfg(target_os = "macos")]
#[test]
fn the_storage_of_a_finished_task_is_reclaimed() {
    use super::support::{TestDir, compile_native};

    const FEW: usize = 200;
    const MANY: usize = 2000;
    /// A leak of what one task leaves grows by more than 40 MB.
    const ALLOWED_GROWTH_BYTES: u64 = 8 * 1024 * 1024;

    let directory = TestDir::new("copy-end-memory").expect("create directory");
    let [few, many] = [FEW, MANY].map(|tasks| {
        let path = directory.join("main.bn");
        std::fs::write(&path, program(tasks)).expect("write test program");
        let artifact = compile_native(&path, &directory);
        let output = std::process::Command::new("/usr/bin/time")
            .arg("-l")
            .arg(&artifact)
            .output()
            .expect("run /usr/bin/time");
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{report}");
        report
            .lines()
            .find(|line| line.contains("maximum resident set size"))
            .and_then(|line| line.split_whitespace().next())
            .and_then(|bytes| bytes.parse::<u64>().ok())
            .expect("time -l reports the peak resident set size")
    });
    assert!(
        many.saturating_sub(few) < ALLOWED_GROWTH_BYTES,
        "{FEW} tasks peak at {few} bytes, {MANY} tasks at {many}"
    );
}
