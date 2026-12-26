// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Breakpoints with a condition, a count of hits or a message to log
//! (ide-tooling.md, "Breakpoints with a condition").

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::{Value, json};

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, TestDirectory};

const PROGRAM: &str = r#"CONST LIMIT AS INTEGER = 7
FUNCTION Twice(n AS INTEGER) AS INTEGER
    RETURN n * 2
END FUNCTION
FUNCTION Start() AS VOID
    LET word AS STRING = "casa"
    FOR i AS INTEGER = 1 TO 10
        LET d AS INTEGER = Twice(i)
        PRINT d
    END FOR
    PRINT word
END FUNCTION
"#;
/// The line that calls `Twice`.
const CALL: u64 = 8;
/// The line that prints `d`.
const PRINT: u64 = 9;
/// What the program prints, whatever its breakpoints do.
const PRINTED: &str = "2\n4\n6\n8\n10\n12\n14\n16\n18\n20\ncasa\n";

/// What a run under breakpoints did.
#[derive(Debug, Default, PartialEq)]
struct Run {
    /// The value of `i` at each stop.
    stops: Vec<String>,
    /// Why a condition stopped the program.
    reasons: Vec<String>,
    log: String,
    printed: String,
}

fn text(value: &Value) -> String {
    value.as_str().expect("a text").to_owned()
}

/// A client that has set `points` in [`PROGRAM`], and the answer.
fn set(points: &Value) -> (Client, TestDirectory, std::path::PathBuf, Vec<Value>) {
    let directory = TestDirectory::new("dap-conditions");
    let program = directory.write("conditions.bn", PROGRAM);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    let arguments = json!({"source": {"path": program}, "breakpoints": points});
    let response = client.request("setBreakpoints", &arguments);
    let answers = response["body"]["breakpoints"].as_array().expect("a list");
    let answers = answers.clone();
    (client, directory, program, answers)
}

/// Runs [`PROGRAM`] to its end with `points`, each of which is accepted.
fn run(points: &Value) -> Run {
    let (mut client, _directory, program, answers) = set(points);
    for answer in &answers {
        assert_eq!(answer["verified"], true, "accepted: {answer}");
    }
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    let mut run = Run::default();
    loop {
        let event = client
            .events
            .pop_front()
            .unwrap_or_else(|| client.next_message());
        let body = &event["body"];
        match event["event"].as_str() {
            Some("output") if body["category"] == "console" => run.log += &text(&body["output"]),
            Some("output") => run.printed += &text(&body["output"]),
            Some("stopped") => {
                assert_eq!(body["reason"], "breakpoint", "the reason of the stop");
                run.reasons.extend(body["text"].as_str().map(str::to_owned));
                let answer = client.request("evaluate", &json!({"expression": "i"}));
                run.stops.push(text(&answer["body"]["result"]));
                client.request("continue", &json!({"threadId": 1}));
            }
            Some("terminated") => return run,
            _ => {}
        }
    }
}

/// The turns of the loop a breakpoint stopped at, with nothing else to tell.
fn assert_stops(point: Value, turns: &[u32]) {
    let ran = run(&Value::Array(vec![point]));
    let expected = Run {
        stops: turns
            .iter()
            .map(|turn| format!("{turn} AS INT32"))
            .collect(),
        printed: PRINTED.to_owned(),
        ..Run::default()
    };
    assert_eq!(ran, expected, "what the run did");
}

#[test]
fn a_condition_stops_only_when_it_is_true() {
    assert_stops(
        json!({"line": PRINT, "condition": "i = 3 OR d >= 18"}),
        &[3, 9, 10],
    );
    assert_stops(
        json!({"line": PRINT, "condition": "i > LIMIT"}),
        &[8, 9, 10],
    );
    assert_stops(json!({"line": PRINT, "condition": "i > 99"}), &[]);
}

#[test]
fn a_hit_condition_counts() {
    assert_stops(json!({"line": PRINT, "hitCondition": "4"}), &[4]);
    assert_stops(json!({"line": PRINT, "hitCondition": ">= 9"}), &[9, 10]);
    assert_stops(json!({"line": PRINT, "hitCondition": "%5"}), &[5, 10]);
    // Only a hit whose condition is true counts.
    let both = json!({"line": PRINT, "condition": "i % 2 = 0", "hitCondition": "3"});
    assert_stops(both, &[6]);
}

/// Coming back from the call a line makes is not coming to the line again.
#[test]
fn a_line_that_calls_is_one_hit() {
    assert_stops(json!({"line": CALL, "hitCondition": "4"}), &[4]);
    assert_stops(json!({"line": CALL, "condition": "i = 2"}), &[2]);
}

#[test]
fn a_log_point_writes_and_goes_on() {
    let point = json!({
        "line": PRINT,
        "condition": "i <= 2",
        "logMessage": "i={i} {word} {word[9]} {i = 2} {\"}\"}",
    });
    let ran = run(&json!([point]));
    assert_eq!(ran.stops, Vec::<String>::new());
    assert_eq!(ran.printed, PRINTED);
    let lines: Vec<&str> = ran.log.lines().collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (line, (start, end)) in lines
        .iter()
        .zip([("i=1 casa ", " FALSE }"), ("i=2 casa ", " TRUE }")])
    {
        assert!(line.starts_with(start) && line.ends_with(end), "{line}");
        assert!(line.contains("INDEX_OUT_OF_BOUNDS"), "{line}");
    }
}

#[test]
fn a_condition_that_fails_stops_and_says_why() {
    for (condition, reason) in [
        ("10 % (i - 2) = 0 AND i = 2", "DIVISION_BY_ZERO"),
        ("nobody = 1", "nobody"),
        ("d", "BOOLEAN"),
    ] {
        let ran = run(&json!([{"line": PRINT, "condition": condition, "hitCondition": "99"}]));
        let first = ran.reasons.first().expect("a reason");
        assert!(
            first.contains(condition) && first.contains(reason),
            "{condition}: {first}"
        );
        assert_eq!(ran.stops.len(), ran.reasons.len(), "{condition}");
        assert_eq!(ran.printed, PRINTED, "{condition}");
    }
}

#[test]
fn what_cannot_be_read_is_refused_when_it_is_set() {
    let long = "i + ".repeat(2000);
    let (_client, _directory, _program, answers) = set(&json!([
        {"line": 6, "condition": "i ="},
        {"line": 7, "condition": "Twice(i) = 2"},
        {"line": 8, "hitCondition": "0"},
        {"line": 9, "hitCondition": "< 3"},
        {"line": 11, "logMessage": "i = {i"},
        {"line": 3, "logMessage": "{}"},
        {"line": 10, "condition": long},
    ]));
    let lines: Vec<&Value> = answers.iter().map(|answer| &answer["line"]).collect();
    assert_eq!(
        lines,
        [6, 7, 8, 9, 11, 3, 10],
        "in the order of the request"
    );
    for answer in &answers {
        assert_eq!(answer["verified"], false, "refused: {answer}");
        let message = text(&answer["message"]);
        assert!(
            message.len() <= bn_limits::debug::REFUSAL_BYTES,
            "{message}"
        );
        assert!(!message.contains("executable"), "{message}");
    }
}

/// A client sends every breakpoint of a file again when one changes.
#[test]
fn setting_a_breakpoint_again_keeps_its_count() {
    let (mut client, _directory, program, _) = set(&json!([{"line": PRINT}]));
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    let _ = client.stopped();
    let again = |points: Value| json!({"source": {"path": program}, "breakpoints": points});
    let counted = json!({"line": PRINT, "hitCondition": "% 2"});
    client.request("setBreakpoints", &again(json!([counted, {"line": CALL}])));
    let turn = |client: &mut Client, line: u64| {
        client.request("continue", &json!({"threadId": 1}));
        let (_, frames) = client.stopped();
        assert_eq!(frames[0]["line"], line, "the paused line");
        let answer = client.request("evaluate", &json!({"expression": "i"}));
        text(&answer["body"]["result"])
    };
    assert_eq!(turn(&mut client, CALL), "2 AS INT32");
    assert_eq!(turn(&mut client, CALL), "3 AS INT32");
    client.request("setBreakpoints", &again(json!([counted])));
    assert_eq!(turn(&mut client, PRINT), "3 AS INT32");
    assert_eq!(turn(&mut client, PRINT), "5 AS INT32");
}

/// A client pairs the answers with what it asked by their place in the list.
#[test]
fn every_breakpoint_asked_has_an_answer_in_its_place() {
    let asked = [
        json!({"line": PRINT}),
        json!({"line": PRINT}),
        json!({"line": 0}),
        json!({}),
        json!({"line": 1}),
        json!({"line": CALL}),
    ];
    let (mut client, _directory, program, answers) = set(&json!(asked));
    let shown: Vec<_> = answers
        .iter()
        .map(|answer| (answer["line"].as_u64(), answer["verified"].as_bool()))
        .collect();
    let refused = |line| (Some(line), Some(false));
    let set = |line| (Some(line), Some(true));
    assert_eq!(
        shown,
        [
            set(PRINT),
            refused(PRINT),
            refused(0),
            refused(0),
            refused(1),
            set(CALL)
        ]
    );
    assert_eq!(answers[1]["message"], "the line already has a breakpoint");
    assert_eq!(answers[2]["message"], "a breakpoint needs a line above 0");
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    for line in [CALL, PRINT, CALL] {
        let (_, frames) = client.stopped();
        assert_eq!(frames[0]["line"], line, "the paused line");
        client.request("continue", &json!({"threadId": 1}));
    }
}

#[test]
fn a_breakpoint_past_the_most_of_a_source_is_refused() {
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    let points: Vec<_> = (1..=1026).map(|line| json!({"line": line})).collect();
    let arguments = json!({"source": {"path": "none.bn"}, "breakpoints": points});
    let response = client.request("setBreakpoints", &arguments);
    let answers = response["body"]["breakpoints"].as_array().expect("a list");
    assert_eq!(answers.len(), 1026);
    let full = "a source holds at most 1024 breakpoints";
    let first = answers.iter().position(|answer| answer["message"] == full);
    assert_eq!(first, Some(1024));
    assert_eq!(answers[1025]["message"], full);
}

/// The answers of a request go in one message, which has a bound.
#[test]
fn a_breakpoint_stays_when_the_next_request_has_no_answer() {
    let (mut client, _directory, program, _) = set(&json!([{"line": PRINT}]));
    let points = vec![json!({"line": CALL}); 50_000];
    let arguments = json!({"source": {"path": program}, "breakpoints": points});
    assert_eq!(
        client.refused("setBreakpoints", &arguments),
        "the request sets more breakpoints than one answer holds"
    );
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    let (_, frames) = client.stopped();
    assert_eq!(frames[0]["line"], PRINT, "the paused line");
}

/// The adapter keeps the breakpoints of a source that is not a file yet, so
/// the client decides how many there are.
#[test]
fn the_breakpoints_of_a_session_take_a_bounded_space() {
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    let mut answer = |source: usize, points: Value| {
        let arguments =
            json!({"source": {"path": format!("none-{source}.bn")}, "breakpoints": points});
        let response = client.request("setBreakpoints", &arguments);
        response["body"]["breakpoints"][0]["message"].clone()
    };
    let large = json!([{"line": 1, "logMessage": "{1}".repeat(10_000)}]);
    let kept = answer(0, json!([{"line": 1}]));
    assert_eq!(answer(0, large.clone()), kept, "one large message fits");
    let refused = (1..100).find(|source| answer(*source, large.clone()) != kept);
    let refused = refused.expect("a session keeps any number of breakpoints");
    assert_eq!(answer(0, large.clone()), kept, "a source is set again");
    answer(0, json!([]));
    assert_eq!(
        answer(refused, large),
        kept,
        "a removed one leaves its space"
    );
}

/// Opening a pipe waits for its writer, and the session would wait with it.
#[cfg(unix)]
#[test]
fn a_source_that_is_not_a_file_does_not_hold_the_session() {
    let directory = TestDirectory::new("dap-pipe");
    let pipe = directory.join("program.bn");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("run mkfifo").success());
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    let points = json!({"source": {"path": pipe}, "breakpoints": [{"line": 1}]});
    let answer = client.request("setBreakpoints", &points);
    let answer = text(&answer["body"]["breakpoints"][0]["message"]);
    assert_eq!(answer, "source is unavailable for breakpoint mapping");
}
