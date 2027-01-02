// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A task function is a plain `FUNCTION` (language/0.7/0.7.md, "Bounded
//! `ASYNC`/`AWAIT`"): `ASYNC(...)` alone makes a task, and the modifier
//! `ASYNC FUNCTION` is refused with a message that says to remove it.

use super::support::{TestDir, assert_all_print, bnc, bni};
use std::fs;

const ADVICE: &str = "remove ASYNC";

/// `bni check`, `bni run` and `bnc` refuse `program` with `wanted`.
fn assert_refused(label: &str, program: &str, wanted: &[&str]) {
    let directory = TestDir::new(&format!("async-modifier-{label}")).expect("a directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("the program");
    let artifact = directory.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let commands = [
        ("bni check", bni().arg("check").arg(&source).output()),
        ("bni run", bni().arg("run").arg(&source).output()),
        ("bnc", bnc().arg(&source).arg("-o").arg(&artifact).output()),
    ];
    for (how, output) in commands {
        let output = output.expect("run the tool");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{label}: {how} accepted it");
        for text in wanted {
            assert!(
                stderr.contains(text),
                "{label}: {how}: no {text:?} in {stderr}"
            );
        }
    }
    assert!(!artifact.exists(), "{label}: bnc left a program");
}

#[test]
fn async_modifier_is_refused_in_a_module_and_in_a_class() {
    const BODY: &str = "FUNCTION Work() AS INTEGER OR Error\n    RETURN 1\nEND FUNCTION\n";
    const START: &str = "FUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n";
    for (label, modifiers) in [("module", "ASYNC "), ("exported", "EXPORT ASYNC ")] {
        assert_refused(
            label,
            &format!("{modifiers}{BODY}{START}"),
            &["E0100", ADVICE, "main.bn:1:"],
        );
    }
    for (label, modifiers) in [
        ("member", "ASYNC "),
        ("public-member", "PUBLIC ASYNC "),
        ("static-member", "PUBLIC STATIC ASYNC "),
        ("async-first", "ASYNC PUBLIC "),
        ("override-member", "OVERRIDE ASYNC "),
    ] {
        assert_refused(
            label,
            &format!("CLASS Q\n{modifiers}{BODY}END CLASS\n{START}"),
            &["E0100", ADVICE, "main.bn:2:"],
        );
    }
    assert_refused(
        "interface-member",
        &format!("INTERFACE Q\nASYNC FUNCTION Work() AS INTEGER\nEND INTERFACE\n{START}"),
        &["E0100", ADVICE, "main.bn:2:"],
    );
    assert_refused(
        "statement",
        &format!("FUNCTION Start() AS VOID\nASYNC {BODY}END FUNCTION\n"),
        &["E0100", ADVICE, "main.bn:2:"],
    );
}

#[test]
fn async_modifier_is_not_needed_for_a_task_of_any_result() {
    let cases = [
        ("VOID", "PRINT \"ran\"", "", "ran\n"),
        ("INTEGER", "RETURN 42", "42\n", ""),
        ("FLOAT", "RETURN 2.5", "2.5\n", ""),
        ("STRING", "RETURN \"text\"", "text\n", ""),
        ("BOOLEAN", "RETURN TRUE", "TRUE\n", ""),
    ];
    for (result, body, value, output) in cases {
        for declared in [result.to_owned(), format!("{result} OR Error")] {
            let show = if result == "VOID" {
                String::new()
            } else {
                "    PRINT r\n".to_owned()
            };
            let program = format!(
                "FUNCTION Work() AS {declared}\n    {body}\nEND FUNCTION\n\
FUNCTION Start() AS VOID OR Error\n    LET t AS Task OR Error = ASYNC(Work)\n    \
IF t IS Error THEN\n        RETURN t\n    END IF\n    \
LET r AS {result} OR Error = AWAIT(t, 5000)\n    \
IF r IS Error THEN\n        RETURN r\n    END IF\n{show}END FUNCTION\n"
            );
            assert_all_print(
                "async-modifier-result",
                &program,
                &format!("{output}{value}"),
            );
        }
    }
}

#[test]
fn async_modifier_gone_a_function_is_judged_where_it_is_submitted() {
    const SUBMIT: &str =
        "FUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC(Work, v)\nEND FUNCTION\n";
    let declarations = [
        ("vector", "", "INT32[2]", "[1, 2]"),
        (
            "object",
            "CLASS Box\n    PUBLIC n AS INTEGER = 0\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
            "Box",
            "NEW Box()",
        ),
        (
            "struct",
            "STRUCT Point\n    x AS INTEGER\nEND STRUCT\n",
            "Point",
            "[1]",
        ),
        ("alternative", "", "INT32 OR STRING", "1"),
    ];
    for (label, prelude, ty, value) in declarations {
        let worker =
            format!("{prelude}FUNCTION Work(v AS {ty}) AS INTEGER\n    RETURN 7\nEND FUNCTION\n");
        // The same function is an ordinary one while nobody submits it.
        assert_all_print(
            &format!("async-modifier-call-{label}"),
            &format!(
                "{worker}FUNCTION Start() AS VOID\n    LET v AS {ty} = {value}\n    PRINT Work(v)\nEND FUNCTION\n"
            ),
            "7\n",
        );
        let submit = SUBMIT.replace(
            "AS VOID\n",
            &format!("AS VOID\n    LET v AS {ty} = {value}\n"),
        );
        assert_refused(label, &format!("{worker}{submit}"), &["TYPE_MISMATCH"]);
    }
    let many = |count: usize, separator: &str, item: &dyn Fn(usize) -> String| {
        (0..count).map(item).collect::<Vec<_>>().join(separator)
    };
    let counted = |count: usize| {
        format!(
            "FUNCTION Work({}) AS INTEGER\n    RETURN p0\nEND FUNCTION\n\
FUNCTION Start() AS VOID OR Error\n    LET t AS Task OR Error = ASYNC(Work, {})\n    \
IF t IS Error THEN\n        RETURN t\n    END IF\n    PRINT AWAIT(t, 5000) AS INTEGER\nEND FUNCTION\n",
            many(count, ", ", &|n| format!("p{n} AS INTEGER")),
            many(count, ", ", &|n| (n + 3).to_string()),
        )
    };
    assert_all_print("async-modifier-eight", &counted(8), "3\n");
    assert_refused("nine", &counted(9), &["TYPE_MISMATCH", "at most 8"]);
    assert_refused(
        "result",
        "FUNCTION Work() AS INT64\n    RETURN 1\nEND FUNCTION\n\
FUNCTION Start() AS VOID\n    LET t AS Task OR Error = ASYNC(Work)\nEND FUNCTION\n",
        &["ASYNC_RETURN_TYPE"],
    );
}
