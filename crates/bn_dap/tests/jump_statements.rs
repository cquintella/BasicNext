// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A line the adapter answers `verified: true` stops the program when it comes
//! to it: `RETURN` without a value, `EXIT`, `CONTINUE` and every other
//! statement of the grammar.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::json;
use std::path::Path;

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, TestDirectory, line_of};

const JUMPS: &str = r#"FUNCTION Quiet(wanted AS BOOLEAN) AS VOID
    LET note AS STRING = "kept"
    IF wanted THEN
        RETURN
    END IF
    PRINT note
END FUNCTION
FUNCTION Start() AS VOID
    Quiet(TRUE)
    FOR i = 1 TO 3
        LET word AS STRING = "w"
        IF i = 1 THEN
            CONTINUE FOR
        END IF
        EXIT FOR
    END FOR
    PRINT "end"
END FUNCTION
"#;

/// Each statement of the grammar, all of them run.
const STATEMENTS: &str = r#"CONST LIMIT AS INTEGER = 2
STRUCT Point
    x AS INTEGER
    y AS INTEGER = 1
END STRUCT
INTERFACE Named
    FUNCTION Name() AS STRING
END INTERFACE
CLASS Base IMPLEMENTS Named
    PUBLIC STATIC made AS INTEGER = 0
    PUBLIC STATIC last AS INTEGER
    PUBLIC size AS INTEGER = 1
    PUBLIC label AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(label AS STRING)
        SELF.label = label
    END FUNCTION
    PUBLIC FUNCTION Name() AS STRING
        RETURN SELF.label
    END FUNCTION
    PUBLIC FUNCTION Touch() AS VOID
        Base.made += 1
        RETURN
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "gone"
    END FUNCTION
END CLASS
CLASS Derived EXTENDS Base
    PUBLIC FUNCTION CONSTRUCTOR()
        SUPER("derived")
    END FUNCTION
    PUBLIC OVERRIDE FUNCTION Name() AS STRING
        RETURN "over"
    END FUNCTION
END CLASS
ASYNC FUNCTION Work(n AS INTEGER) AS INTEGER OR Error
    RETURN n
END FUNCTION
FUNCTION Pair() AS INTEGER[2]
    RETURN [1, 2]
END FUNCTION
FUNCTION Empty() AS VOID
END FUNCTION
FUNCTION Start() AS VOID
    LET a, b AS INTEGER = 1, 2
    LET later AS INTEGER
    LET maybe AS INTEGER OR NULL = NULL
    LET [c, d] = Pair()
    CONST TWICE = 4
    CONST SHOUT AS STRING = "x"
    later = a
    later += TWICE
    later++
    --later
    LET object AS Derived = NEW Derived()
    object.Touch()
    LET base AS Base = NEW Base("base")
    PRINT object.Name(), base.Name()
    object.size = 3
    LET numbers AS INTEGER[3] = [1, 2, 3]
    numbers[0] = 5
    LET point AS Point
    point.x = 4
    PRINT
    PRINT later, b, c, d, SHOUT
    EPRINT "err"
    EPRINT
    LET typed AS STRING OR EOF = ""
    INPUT typed
    INPUT "prompt", typed
    RELEASE object
    Empty()
    IF a = 2 THEN
        PRINT "no"
    ELSE IF a = 1 THEN
        PRINT "yes"
    ELSE
        PRINT "never"
    END IF
    IF a = 9 THEN
        PRINT "no"
    ELSE
        PRINT "else"
    END IF
    IF a = 1 THEN PRINT "one" ELSE PRINT "other"
    IF a = 1 THEN Empty()
    WHILE TRUE
        a += 1
        IF a < 4 THEN
            CONTINUE WHILE
        END IF
        EXIT WHILE
    END WHILE
    REPEAT
        a += 1
        IF a = 6 THEN CONTINUE REPEAT
        IF a > 7 THEN EXIT REPEAT
    UNTIL a > 10
    END REPEAT
    REPEAT
        EXIT REPEAT
    UNTIL FALSE
    END REPEAT
    FOR i AS INTEGER = 1 TO 5 STEP 2
        IF i = 1 THEN
            CONTINUE FOR
        END IF
        EXIT FOR
    END FOR
    FOR EACH n IN numbers
        b += n
    END FOR
    LET task AS Task OR Error = ASYNC(Work, 1)
    IF task IS Task THEN
        LET done AS INTEGER OR Error = AWAIT(task, 5000)
        IF done IS INTEGER THEN PRINT done + LIMIT
    END IF
    STOP 0
END FUNCTION
"#;

/// Lines of [`STATEMENTS`] the program does not come to.
const NOT_REACHED: [&str; 3] = ["PRINT \"no\"", "PRINT \"never\"", "UNTIL FALSE"];

/// Starts `program` with a breakpoint asked at each of `lines`, and returns
/// the client and the lines answered `verified: true`.
fn started(program: &Path, lines: impl Iterator<Item = u64>) -> (Client, Vec<u64>) {
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    client.request("launch", &json!({"program": program}));
    let points: Vec<_> = lines.map(|line| json!({"line": line})).collect();
    let answer = client.request(
        "setBreakpoints",
        &json!({"source": {"path": program}, "breakpoints": points}),
    );
    client.request("configurationDone", &json!({}));
    let answers = answer["body"]["breakpoints"].as_array().expect("answers");
    let verified = answers.iter().filter(|answer| answer["verified"] == true);
    (client, verified.map(line_of).collect())
}

/// The line of each stop until the program ends, going on with `command`.
fn stops(client: &mut Client, command: &str) -> Vec<u64> {
    let mut lines = Vec::new();
    loop {
        let message = client.events.pop_front();
        let message = message.unwrap_or_else(|| client.next_message());
        if message["event"] == "terminated" {
            return lines;
        }
        if message["event"] == "stopped" {
            let thread = message["body"]["threadId"].clone();
            let stack = client.request("stackTrace", &json!({"threadId": thread}));
            lines.push(line_of(&stack["body"]["stackFrames"][0]));
            client.send(command, &json!({"threadId": thread}));
        }
    }
}

#[test]
fn a_breakpoint_at_a_jump_stops_once_with_its_locals() {
    let directory = TestDirectory::new("dap-jump-breakpoint");
    let program = directory.write("main.bn", JUMPS);
    let (mut client, verified) = started(&program, [4, 13, 15].into_iter());
    assert_eq!(verified, [4, 13, 15], "the breakpoints");
    let (reason, frames) = client.stopped();
    assert_eq!(
        (reason.as_str(), line_of(&frames[0])),
        ("breakpoint", 4),
        "RETURN"
    );
    let scopes = client.request("scopes", &json!({"frameId": frames[0]["id"]}));
    let reference = scopes["body"]["scopes"][0]["variablesReference"].clone();
    let variables = client.request("variables", &json!({"variablesReference": reference}));
    assert!(
        variables.to_string().contains("kept"),
        "the locals are still there: {variables}"
    );
    client.request("continue", &json!({"threadId": 1}));
    assert_eq!(
        stops(&mut client, "continue"),
        [13, 15],
        "CONTINUE and EXIT"
    );
}

#[test]
fn a_step_stops_once_at_each_jump() {
    let directory = TestDirectory::new("dap-jump-step");
    let program = directory.write("main.bn", JUMPS);
    let (mut client, _) = started(&program, std::iter::once(9));
    let lines = stops(&mut client, "stepIn");
    assert_eq!(
        lines,
        [9, 2, 3, 4, 10, 11, 12, 13, 10, 11, 12, 15, 17],
        "the lines a step stops at"
    );
}

/// Whether `line` only ends or divides a statement.
fn is_end(line: &str) -> bool {
    line.starts_with("END ") || ["ELSE", "REPEAT"].contains(&line)
}

#[test]
fn every_verified_line_stops() {
    let directory = TestDirectory::new("dap-jump-verified");
    let program = directory.write("main.bn", STATEMENTS);
    let count = STATEMENTS.lines().count() as u64;
    let (mut client, verified) = started(&program, 1..=count);
    let reached = stops(&mut client, "continue");
    let missed: Vec<String> = (1..)
        .zip(STATEMENTS.lines())
        .filter(|(line, _)| verified.contains(line) && !reached.contains(line))
        .filter(|(_, text)| !NOT_REACHED.contains(&text.trim()))
        .map(|(line, text)| format!("{line}: {}", text.trim()))
        .collect();
    assert_eq!(missed, Vec::<String>::new(), "verified, never stopped at");
    let unverified: Vec<&str> = STATEMENTS
        .lines()
        .zip(1..)
        .skip_while(|(line, _)| !line.starts_with("FUNCTION Start"))
        .skip(1)
        .filter(|(line, number)| !verified.contains(number) && !is_end(line.trim()))
        .map(|(line, _)| line.trim())
        .collect();
    assert_eq!(unverified, Vec::<&str>::new(), "statements refused");
}
