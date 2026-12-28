// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `evaluate` in a paused session: a closed set of read-only expressions,
//! answered by the paused interpreter without running code of the program.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

use serde_json::json;

#[path = "support/dap_client.rs"]
#[allow(dead_code, reason = "each test file uses part of the client")]
mod dap_client;

use dap_client::{Client, TestDirectory};

const PROGRAM: &str = r#"CONST LIMIT AS INTEGER = 40
CLASS Node
    PUBLIC value AS INTEGER = 7
    PUBLIC next AS Node OR NULL = NULL
    PUBLIC STATIC made AS INTEGER = 0
    PUBLIC FUNCTION CONSTRUCTOR()
        Node.made = Node.made + 1
    END FUNCTION
    PUBLIC FUNCTION Touch() AS INTEGER
        PRINT "touched"
        SELF.value = SELF.value + 1
        RETURN SELF.value
    END FUNCTION
    PUBLIC FUNCTION Look() AS VOID
        PRINT SELF.value
    END FUNCTION
END CLASS
STRUCT Point
    x AS INTEGER = 4
    cells AS FLOAT[2] = [1.5, 2.5]
END STRUCT
FUNCTION Start() AS VOID
    LET node AS Node = NEW Node()
    LET point AS Point
    LET grid AS INTEGER[2][2] = [[1, 2], [3, 4]]
    LET big AS INTEGER = 2147483647
    LET wide AS INT64 = 2147483648
    LET small AS FLOAT32 = 0.1
    LET word AS STRING = "casa"
    LET ready AS BOOLEAN = TRUE
    PRINT node.value, point.x, grid[0][0], big, wide, small, word, ready
    node.Look()
    PRINT 10 % (big - 2147483647)
END FUNCTION
"#;
/// The line of the first `PRINT` of `Start`, where every binding has a value.
const PRINT_LINE: u64 = 31;
/// The line of the body of `Node.Look`.
const LOOK_LINE: u64 = 15;

/// The program paused at `line`.
fn paused_at(line: u64) -> (Client, TestDirectory) {
    let directory = TestDirectory::new("dap-evaluate");
    let program = directory.write("evaluate.bn", PROGRAM);
    let mut client = Client::start();
    client.launch(&program, false, &[(&program, &[line])]);
    let (reason, frames) = client.stopped();
    assert_eq!(reason, "breakpoint", "the reason of the stop");
    assert_eq!(frames[0]["line"], line, "the paused frame");
    (client, directory)
}

fn answer(client: &mut Client, expression: &str) -> String {
    let response = client.request("evaluate", &json!({"expression": expression, "frameId": 1}));
    response["body"]["result"]
        .as_str()
        .expect("a result")
        .to_owned()
}

fn assert_answers(client: &mut Client, cases: &[(&str, &str)]) {
    for (expression, expected) in cases {
        assert_eq!(answer(client, expression), *expected, "{expression}");
    }
}

#[test]
fn names_fields_and_indexes_are_read() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    assert_answers(
        &mut client,
        &[
            ("big", "2147483647 AS INT32"),
            ("node.value", "7 AS INT32"),
            ("node.next", "NULL"),
            ("point.x", "4 AS INT32"),
            ("point.cells[1]", "2.5 AS FLOAT64"),
            ("grid[1][0]", "3 AS INT32"),
            ("word[3]", "\"a\" AS STRING"),
            ("Node.made", "1 AS INT32"),
            ("LIMIT", "40 AS INT32"),
        ],
    );
}

#[test]
fn operators_follow_the_language() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    assert_answers(
        &mut client,
        &[
            ("node.value + point.x * 2", "15 AS INT32"),
            ("wide + 1", "2147483649 AS INT64"),
            ("2147483647 + 1", "2147483648 AS INT64"),
            ("7 / 2", "3.5 AS FLOAT64"),
            ("-7 DIV 2", "-4 AS INT32"),
            ("-7 % 4", "1 AS INT32"),
            ("small = 0.1", "TRUE AS BOOLEAN"),
            ("LIMIT - node.value >= 33", "TRUE AS BOOLEAN"),
            ("word < \"casas\"", "TRUE AS BOOLEAN"),
            ("node.next IS NULL", "TRUE AS BOOLEAN"),
            ("node IS Node", "TRUE AS BOOLEAN"),
            ("NOT ready XOR TRUE", "TRUE AS BOOLEAN"),
            ("node.next = NULL OR node.next.value = 1", "TRUE AS BOOLEAN"),
            (
                "node.next <> NULL AND node.next.value = 1",
                "FALSE AS BOOLEAN",
            ),
        ],
    );
}

#[test]
fn a_failure_is_the_answer_and_the_program_goes_on() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    for (expression, code) in [
        ("big + 1", "NUMERIC_OVERFLOW"),
        ("grid[2][0]", "INDEX_OUT_OF_BOUNDS"),
        ("10 % (big - 2147483647)", "DIVISION_BY_ZERO"),
        ("node.next.value", "NULL_POINTER_ACCESS"),
        ("word + 1", "TYPE_MISMATCH"),
        ("word + word", "TYPE_MISMATCH"),
        ("missing", "NAME_NOT_FOUND"),
        ("node.missing", "NAME_NOT_FOUND"),
        ("node IS Missing", "NAME_NOT_FOUND"),
    ] {
        let answer = answer(&mut client, expression);
        assert!(answer.starts_with(code), "{expression}: {answer}");
    }
    client.request("continue", &json!({"threadId": 1}));
    let output = client.event("output");
    assert_eq!(
        output["body"]["output"], "7 4 1 2147483647 2147483648 0.1 casa TRUE\n",
        "the program went on"
    );
}

#[test]
fn an_expression_that_could_run_code_is_refused() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    for expression in [
        "node.Touch()",
        "NEW Node()",
        "big++",
        "INPUT()",
        "HOST.Args[0]",
        "big AS INT64",
        "LEN(word)",
        "[1, 2]",
        "big = ",
        "",
    ] {
        let message = client.refused("evaluate", &json!({"expression": expression}));
        assert!(!message.is_empty(), "{expression}");
    }
    assert_answers(&mut client, &[("node.value", "7 AS INT32")]);
    client.request("continue", &json!({"threadId": 1}));
    let output = client.event("output");
    assert!(
        !output.to_string().contains("touched"),
        "a refused call ran: {output}"
    );
}

#[test]
fn an_expression_past_a_limit_is_refused() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    let long = format!(
        "word = \"{}\"",
        "a".repeat(bn_limits::debug::EXPRESSION_BYTES)
    );
    let deep = format!("big{}", " + big".repeat(bn_limits::debug::EXPRESSION_DEPTH));
    for expression in [long, deep] {
        let message = client.refused("evaluate", &json!({"expression": expression}));
        assert!(message.contains("limit"), "{message}");
    }
    assert_answers(&mut client, &[("big", "2147483647 AS INT32")]);
}

/// A block that ended leaves its bindings in the frame of the interpreter; the
/// statement the program is paused at names only its own.
#[test]
fn a_binding_of_an_ended_block_is_not_seen() {
    let directory = TestDirectory::new("dap-evaluate");
    let program = directory.write(
        "scopes.bn",
        "FUNCTION Start() AS VOID\n    FOR k AS INTEGER = 1 TO 2\n        \
         FOR i AS INTEGER = 1 TO 1\n            PRINT i\n        END FOR\n        \
         FOR i AS INTEGER = 10 TO 10\n            LET q AS INTEGER = i\n            \
         PRINT q\n        END FOR\n        PRINT k\n    END FOR\nEND FUNCTION\n",
    );
    let mut client = Client::start();
    client.launch(&program, false, &[(&program, &[4, 7, 8, 10])]);
    for turn in ["1", "2"] {
        for (line, seen) in [
            (4, &[("i", "1")][..]),
            (7, &[("i", "10")]),
            (8, &[("i", "10"), ("q", "10")]),
            (10, &[]),
        ] {
            let (_, frames) = client.stopped();
            assert_eq!(frames[0]["line"], line, "the paused line");
            let expected: Vec<(String, String)> = seen
                .iter()
                .chain(&[("k", turn)])
                .map(|(name, value)| ((*name).to_owned(), format!("{value} AS INT32")))
                .collect();
            for (name, value) in &expected {
                assert_eq!(&answer(&mut client, name), value, "{name}, line {line}");
            }
            let response = client.request("variables", &json!({"variablesReference": 1}));
            let listed = response["body"]["variables"].as_array().expect("a list");
            let mut listed: Vec<(String, String)> = listed
                .iter()
                .map(|variable| {
                    let text = |key: &str| variable[key].as_str().expect("a text").to_owned();
                    (text("name"), text("value"))
                })
                .collect();
            listed.sort();
            let mut expected = expected;
            expected.sort();
            assert_eq!(listed, expected, "line {line}");
            client.request("continue", &json!({"threadId": 1}));
        }
    }
}

#[test]
fn a_long_value_does_not_end_the_session() {
    let directory = TestDirectory::new("dap-evaluate");
    let program = directory.write(
        "long.bn",
        "FUNCTION Start() AS VOID\n    LET text AS STRING = \"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\"\n    \
         FOR i AS INTEGER = 1 TO 18\n        text = text + text\n    END FOR\n    \
         LET a AS STRING = text\n    LET b AS STRING = text\n    LET c AS STRING = text\n    \
         LET d AS STRING = text\n    LET e AS STRING = text\n    LET f AS STRING = text\n    \
         LET g AS STRING = text\n    LET h AS STRING = text\n    \
         PRINT LEN(text), LEN(a + b + c + d + e + f + g + h)\nEND FUNCTION\n",
    );
    let mut client = Client::start();
    client.launch(&program, false, &[(&program, &[14])]);
    let _ = client.stopped();
    let shown = answer(&mut client, "text");
    assert!(shown.len() <= bn_limits::debug::ANSWER_BYTES && shown.ends_with('…'));
    let response = client.request("variables", &json!({"variablesReference": 1}));
    let variables = response["body"]["variables"].as_array().expect("a list");
    assert_eq!(variables.len(), 9, "every variable keeps its name");
    assert_answers(&mut client, &[("text[0]", "\"\"\" AS STRING")]);
}

#[test]
fn the_frame_that_is_paused_answers() {
    let (mut client, _directory) = paused_at(LOOK_LINE);
    assert_answers(
        &mut client,
        &[
            ("SELF.value + 1", "8 AS INT32"),
            ("SELF.next IS NULL", "TRUE AS BOOLEAN"),
        ],
    );
    let message = client.refused("evaluate", &json!({"expression": "1 + 1", "frameId": 2}));
    assert!(message.contains("frame"), "{message}");
}

#[test]
fn after_a_fatal_error_only_names_are_answered() {
    let directory = TestDirectory::new("dap-evaluate");
    let program = directory.write("evaluate.bn", PROGRAM);
    let mut client = Client::start();
    client.request(
        "setExceptionBreakpoints",
        &json!({"filters": ["runtimeError"]}),
    );
    client.launch(&program, false, &[]);
    let (reason, _) = client.stopped();
    assert_eq!(reason, "exception", "the reason of the stop");
    assert_answers(&mut client, &[("big", "2147483647 AS INT32")]);
    let message = client.refused("evaluate", &json!({"expression": "big - 1"}));
    assert!(message.contains("error"), "{message}");
}

/// A name is the type the module of the paused function gives it.
#[test]
fn a_type_test_reads_the_name_in_the_module_of_the_paused_function() {
    let directory = TestDirectory::new("dap-evaluate");
    let library = directory.write(
        "Lib.bn",
        "EXPORT CLASS Node\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\n\
         EXPORT CLASS Other\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\n\
         EXPORT FUNCTION Look(node AS Node) AS VOID\n    PRINT \"look\"\nEND FUNCTION\n",
    );
    let program = directory.write(
        "main.bn",
        "IMPORT Lib AS Lib\n\nCLASS Node\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n\
         END CLASS\n\nFUNCTION Start() AS VOID\n    LET theirs AS Lib.Node = NEW Lib.Node()\n    \
         LET own AS Node = NEW Node()\n    PRINT \"start\"\n    Lib.Look(theirs)\nEND FUNCTION\n",
    );
    let mut client = Client::start();
    client.launch(&program, false, &[(&program, &[11]), (&library, &[12])]);
    let _ = client.stopped();
    assert_answers(
        &mut client,
        &[
            ("own IS Node", "TRUE AS BOOLEAN"),
            ("theirs IS Node", "FALSE AS BOOLEAN"),
        ],
    );
    // A type only the other module has is not a name here.
    let message = answer(&mut client, "theirs IS Other");
    assert!(message.starts_with("NAME_NOT_FOUND"), "{message}");
    client.request("continue", &json!({"threadId": 1}));
    let _ = client.stopped();
    assert_answers(&mut client, &[("node IS Node", "TRUE AS BOOLEAN")]);
}

/// The debugger answers `IS` for each word of the list.
#[test]
fn every_word_is_tests_is_known_in_a_paused_frame() {
    let (mut client, _directory) = paused_at(PRINT_LINE);
    for word in bn_frontend::types::test_word::TestWord::ALL {
        let word = word.spelling();
        let expected = "FALSE AS BOOLEAN";
        assert_answers(&mut client, &[(&format!("node IS {word}"), expected)]);
    }
}

/// The name of a tested value is a local of the branch that can use it.
#[test]
fn the_name_of_a_tested_value_is_a_local_of_its_branch() {
    let directory = TestDirectory::new("dap-evaluate");
    let program = directory.write(
        "tested.bn",
        "FUNCTION Read() AS INTEGER OR NULL\n    RETURN 41\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\n    IF Read() IS INTEGER AS found THEN\n        \
         PRINT found\n    END IF\n    PRINT \"after\"\nEND FUNCTION\n",
    );
    let mut client = Client::start();
    client.launch(&program, false, &[(&program, &[7, 9])]);
    let _ = client.stopped();
    assert_answers(&mut client, &[("found + 1", "42 AS INT32")]);
    assert_answers(
        &mut client,
        &[
            ("found IS NOT INTEGER", "FALSE AS BOOLEAN"),
            ("found IS NOT NULL", "TRUE AS BOOLEAN"),
        ],
    );
    let message = client.refused(
        "evaluate",
        &json!({"expression": "found IS INTEGER AS other"}),
    );
    assert!(message.contains("debugger expression"), "{message}");
    client.request("continue", &json!({"threadId": 1}));
    let _ = client.stopped();
    let message = answer(&mut client, "found");
    assert!(message.starts_with("NAME_NOT_FOUND"), "{message}");
}

#[test]
fn alternatives_compare_by_the_member_they_hold() {
    let source = r"STRUCT Box
    item AS INTEGER OR INT64 = 5 AS INTEGER
END STRUCT

CLASS Shared
    PUBLIC STATIC item AS INTEGER OR INT64 = 5 AS INTEGER
END CLASS

FUNCTION Check(wide AS INTEGER OR INT64) AS VOID
    LET small AS INTEGER OR INT64 = 5 AS INTEGER
    LET plain AS INT64 = 5
    LET optional AS INT64 OR NULL = 5
    LET box AS Box
    LET ready AS INTEGER OR INT64 = Shared.item
    LET ambiguous AS BYTE OR INT16 = 5 AS BYTE
    PRINT wide = small
    PRINT box.item = plain, Shared.item = plain
END FUNCTION

FUNCTION Start() AS VOID
    Check(5 AS INT64)
END FUNCTION
";
    let line_of = |statement| {
        source
            .lines()
            .position(|line| line.trim_start() == statement)
            .expect("source line")
            + 1
    };
    let conditional = line_of("PRINT wide = small");
    let later = line_of("PRINT box.item = plain, Shared.item = plain");
    let directory = TestDirectory::new("dap-alternative-equality");
    let program = directory.write("alternatives.bn", source);
    let mut client = Client::start();
    client.request("initialize", &json!({"adapterID": "bn"}));
    let response = client.request(
        "setBreakpoints",
        &json!({
            "source":{"path":program},
            "breakpoints":[{"line":conditional,"condition":"wide = small"},{"line":later}]
        }),
    );
    assert_eq!(response["body"]["breakpoints"][0]["verified"], true);
    client.request("launch", &json!({"program": program}));
    client.request("configurationDone", &json!({}));
    let (reason, frames) = client.stopped();
    assert_eq!(reason, "breakpoint");
    assert_eq!(frames[0]["line"], later, "the false condition is skipped");
    assert_answers(
        &mut client,
        &[
            ("wide = small", "FALSE AS BOOLEAN"),
            ("wide <> small", "TRUE AS BOOLEAN"),
            ("wide = 5", "FALSE AS BOOLEAN"),
            ("small = 5", "TRUE AS BOOLEAN"),
            ("optional = 5", "TRUE AS BOOLEAN"),
            ("box.item = plain", "FALSE AS BOOLEAN"),
            ("Shared.item = plain", "FALSE AS BOOLEAN"),
        ],
    );
    assert!(answer(&mut client, "ambiguous = 5").contains("TYPE_MISMATCH"));
}
