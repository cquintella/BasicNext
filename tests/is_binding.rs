// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `value IS T AS name` keeps the tested value in the immutable local `name`,
//! of type `T`, which can be named where the test narrows a local (0.7.md,
//! "`IS` narrowing"). `bni` and `bnc` print the same.

#![allow(
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

use std::process::{Command, Output};

use support::{TestDir, bnc, bni};

/// A node that tells when it dies, and a holder whose field is tested.
const NODES: &str = r#"CLASS Node
    PUBLIC value AS INTEGER = 0
    PUBLIC following AS Node OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(value AS INTEGER, following AS Node OR NULL)
        SELF.value = value
        SELF.following = following
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "~", SELF.value
    END FUNCTION
END CLASS

CLASS Holder
    PUBLIC item AS Node OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(item AS Node OR NULL)
        SELF.item = item
    END FUNCTION
    PUBLIC FUNCTION Show() AS VOID
        IF SELF.item IS Node AS node THEN
            PRINT "has", node.value
        ELSE
            PRINT "empty"
        END IF
    END FUNCTION
END CLASS

FUNCTION Make(value AS INTEGER) AS Node OR NULL
    PRINT "make", value
    IF value < 0 THEN RETURN NULL
    RETURN NEW Node(value, NULL)
END FUNCTION

"#;

fn run(source: &str) -> [(&'static str, Output); 2] {
    let folder = TestDir::new("is-binding").expect("a folder");
    let program = folder.join("program.bn");
    std::fs::write(&program, source).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    [
        (
            "bni",
            bni().arg("run").arg(&program).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run the program"),
        ),
    ]
}

fn prints(body: &str, expected: &str) {
    for (backend, output) in run(&format!("{NODES}{body}")) {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected.trim_start(),
            "{backend}: {output:?}"
        );
        assert!(output.status.success(), "{backend}: {output:?}");
        assert!(output.stderr.is_empty(), "{backend}: {output:?}");
    }
}

/// `bni check` and `bnc` refuse `body` with `code`.
fn refused(body: &str, code: &str) {
    let folder = TestDir::new("is-binding-refused").expect("a folder");
    let program = folder.join("program.bn");
    std::fs::write(&program, format!("{NODES}{body}")).expect("write the program");
    let artifact = folder.join("program.out");
    let checked = bni().arg("check").arg(&program).output().expect("run bni");
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    for (command, output) in [("bni check", checked), ("bnc", built)] {
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{command} accepts:\n{body}");
        assert!(text.contains(code), "{command}: {text}\n{body}");
    }
}

#[test]
fn a_tested_field_is_named_in_the_branch_that_has_it() {
    prints(
        r"FUNCTION Start() AS VOID
    LET full AS Holder = NEW Holder(NEW Node(7, NULL))
    LET bare AS Holder = NEW Holder(NULL)
    full.Show()
    bare.Show()
END FUNCTION
",
        "
has 7
empty
~ 7
",
    );
}

#[test]
fn a_list_is_walked_through_its_field() {
    prints(
        r#"FUNCTION Start() AS VOID
    LET cursor AS Node = NEW Node(1, NEW Node(2, NEW Node(3, NULL)))
    WHILE cursor.following IS Node AS next
        PRINT "next", next.value
        cursor = next
        PRINT "moved"
    END WHILE
    PRINT "last", cursor.value
END FUNCTION
"#,
        "
next 2
~ 1
moved
next 3
~ 2
moved
last 3
~ 3
",
    );
}

#[test]
fn the_value_is_evaluated_once_and_ends_with_the_name() {
    prints(
        r#"FUNCTION Start() AS VOID
    IF Make(4) IS Node AS made THEN
        PRINT "made", made.value
    END IF
    PRINT "after"
    IF Make(-1) IS Node AS none THEN
        PRINT none.value
    ELSE IF Make(5) IS Node AS none THEN
        PRINT "second", none.value
    END IF
    LET items AS Holder[2] = [NEW Holder(NULL), NEW Holder(NEW Node(6, NULL))]
    FOR i = 0 TO 1
        IF items[i].item IS Node AS item THEN PRINT i, item.value ELSE PRINT i, "none"
    END FOR
END FUNCTION
"#,
        "
make 4
made 4
~ 4
after
make -1
make 5
second 5
~ 5
0 none
1 6
~ 6
",
    );
}

#[test]
fn the_object_lives_while_the_name_does() {
    prints(
        r#"FUNCTION Start() AS VOID
    LET holder AS Holder = NEW Holder(NEW Node(8, NULL))
    IF holder.item IS Node AS node THEN
        holder.item = NULL
        PRINT "still", node.value
    END IF
    PRINT "gone"
END FUNCTION
"#,
        "
still 8
~ 8
gone
",
    );
}

#[test]
fn the_name_follows_and_or_not_and_a_branch_that_returns() {
    prints(
        r#"FUNCTION Big(holder AS Holder) AS STRING
    IF holder.item IS Node AS node AND node.value > 5 THEN RETURN "big"
    IF NOT (holder.item IS Node AS node) OR node.value < 0 THEN
        RETURN "none"
    ELSE
        RETURN "small"
    END IF
END FUNCTION

FUNCTION Value(holder AS Holder) AS INTEGER
    IF NOT (holder.item IS Node AS node) THEN
        RETURN -1
    END IF
    holder.item = NULL
    PRINT "kept"
    RETURN node.value
END FUNCTION

FUNCTION Start() AS VOID
    LET holder AS Holder = NEW Holder(NEW Node(9, NULL))
    LET positive AS BOOLEAN = holder.item IS Node AS node AND node.value > 0
    PRINT positive, Big(holder), Big(NEW Holder(NULL)), Big(NEW Holder(NEW Node(2, NULL)))
    PRINT Value(holder), Value(holder)
END FUNCTION
"#,
        "
TRUE big none small
~ 2
kept
~ 9
9 -1
",
    );
}

/// The name of a test that did not run holds nothing, and every way out of
/// the place that names it lets the value go once.
#[test]
fn every_way_out_releases_the_value_once() {
    prints(
        r#"FUNCTION Pick(run AS BOOLEAN, value AS INTEGER) AS INTEGER
    IF run AND Make(value) IS Node AS node AND node.value > 1 THEN
        RETURN node.value
    ELSE IF NOT run THEN
        PRINT "skipped"
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    PRINT Pick(FALSE, 1)
    PRINT Pick(TRUE, 1)
    PRINT Pick(TRUE, 2)
    LET turn AS INTEGER = 0
    WHILE Make(turn) IS Node AS node
        turn = turn + 1
        IF node.value = 0 THEN CONTINUE WHILE
        IF node.value = 1 THEN EXIT WHILE
        PRINT "not here"
    END WHILE
    PRINT "end"
END FUNCTION
"#,
        "
skipped
0
make 1
~ 1
0
make 2
~ 2
2
make 0
~ 0
make 1
~ 1
end
",
    );
}

#[test]
fn a_stop_releases_the_named_value() {
    for (backend, output) in run(&format!(
        "{NODES}{}",
        r"FUNCTION Start() AS VOID
    IF Make(3) IS Node AS node THEN
        STOP node.value
    END IF
END FUNCTION
"
    )) {
        let text = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(text, "make 3\n~ 3\n", "{backend}: {output:?}");
        assert_eq!(output.status.code(), Some(3), "{backend}: {output:?}");
    }
}

#[test]
fn the_name_holds_a_value_of_any_member() {
    prints(
        r#"FUNCTION Read(at AS INTEGER) AS INTEGER OR STRING OR Error
    IF at = 0 THEN RETURN 41
    IF at = 1 THEN RETURN "text"
    RETURN NEW Error("D", 5, "op", "why", "cause")
END FUNCTION

FUNCTION Start() AS VOID
    FOR at = 0 TO 2
        IF Read(at) IS INTEGER AS number THEN
            PRINT number + 1
        ELSE IF Read(at) IS STRING AS text THEN
            PRINT text + "!"
        ELSE IF Read(at) IS Error AS problem THEN
            PRINT problem.Message
        END IF
    END FOR
END FUNCTION
"#,
        "
42
text!
why
",
    );
}

#[test]
fn a_test_converted_to_text_keeps_its_result() {
    prints(
        r#"FUNCTION Start() AS VOID
    LET x AS INTEGER OR NULL = 1
    PRINT (x IS INTEGER) AS STRING
    PRINT ((x IS INTEGER) AS STRING) + "!"
END FUNCTION
"#,
        "
TRUE
TRUE!
",
    );
}

#[test]
fn a_name_that_no_place_narrows_is_refused() {
    let start = |body: &str| {
        format!(
            "FUNCTION Start() AS VOID\n    LET h AS Holder = NEW Holder(NULL)\n{body}\nEND FUNCTION\n"
        )
    };
    for body in [
        "    LET ok AS BOOLEAN = h.item IS Node AS node\n    PRINT ok",
        "    PRINT h.item IS Node AS node",
        "    IF h.item IS Node AS node OR TRUE THEN PRINT 1",
        "    IF NOT (h.item IS Node AS node) THEN\n        PRINT 1\n    END IF",
        "    WHILE NOT (h.item IS Node AS node)\n        PRINT 1\n    END WHILE",
        "    REPEAT\n        PRINT 1\n    UNTIL h.item IS Node AS node\n    END REPEAT",
        "    IF h.item IS Node AS node XOR TRUE THEN PRINT 1",
    ] {
        refused(&start(body), "INVALID_ALTERNATIVE_USE");
    }
}

#[test]
fn the_name_is_an_immutable_local_of_its_place() {
    let start = |body: &str| {
        format!(
            "FUNCTION Start() AS VOID\n    LET h AS Holder = NEW Holder(NULL)\n{body}\nEND FUNCTION\n"
        )
    };
    for (body, code) in [
        (
            "    IF h.item IS Node AS node THEN\n        node = NEW Node(1, NULL)\n    END IF",
            "TYPE_MISMATCH",
        ),
        (
            "    IF h.item IS Node AS node THEN\n        PRINT 1\n    ELSE\n        PRINT node.value\n    END IF",
            "NAME_NOT_FOUND",
        ),
        (
            "    IF h.item IS Node AS node THEN\n        PRINT node.value\n    END IF\n    PRINT node.value",
            "NAME_NOT_FOUND",
        ),
        ("    IF h.item IS Node AS h THEN PRINT 1", "DUPLICATE_NAME"),
        (
            "    IF h.item IS Node AS n AND h.item IS Node AS n THEN PRINT 1",
            "DUPLICATE_NAME",
        ),
        (
            "    IF h.item IS Node AS node THEN\n        LET node AS INTEGER = 1\n        PRINT node\n    END IF",
            "DUPLICATE_NAME",
        ),
        (
            "    IF h IS Holder AS same THEN PRINT same.item IS NULL",
            "INVALID_ALTERNATIVE_USE",
        ),
        (
            "    IF h.item IS Node THEN\n        PRINT h.item.value\n    END IF",
            "TYPE_MISMATCH",
        ),
        ("    IF h.item IS NULL AS nothing THEN PRINT 1", "E0100"),
    ] {
        refused(&start(body), code);
    }
}
