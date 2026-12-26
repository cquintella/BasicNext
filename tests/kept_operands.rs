// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A value read from a field, a `STATIC` or an element stays alive until its
//! last use, even when a call replaces what the place holds (0.7.md, "Memory
//! model (ARC)", lifetime points). `bni` and `bnc` print the same.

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

/// What the programs below replace: `Swap` gives every place a new content.
/// Each text is built at run time, so its buffer is counted.
const PLACES: &str = r#"CLASS Node
    PUBLIC text AS STRING = ""
    PUBLIC pair AS STRING[2] = ["", ""]
    PUBLIC FUNCTION CONSTRUCTOR(text AS STRING)
        SELF.text = text + STR(1)
        SELF.pair[0] = "p" + SELF.text
    END FUNCTION
    PUBLIC FUNCTION Rename(added AS STRING) AS STRING
        PRINT G.Swap()
        RETURN SELF.text + added
    END FUNCTION
END CLASS

CLASS G
    PUBLIC STATIC text AS STRING = ""
    PUBLIC STATIC maybe AS STRING OR NULL = NULL
    PUBLIC STATIC items AS STRING[2] = ["", ""]
    PUBLIC STATIC node AS Node = NEW Node("first")
    PUBLIC STATIC region AS POINTER TO INTEGER[] = NEW INTEGER[2]
    PUBLIC STATIC FUNCTION Fill(tag AS STRING) AS VOID
        G.text = tag + STR(1)
        G.maybe = tag + STR(2)
        G.items[0] = tag + STR(3)
        G.node = NEW Node(tag)
        G.region = NEW INTEGER[2]
        G.region[0] = LEN(G.text)
    END FUNCTION
    PUBLIC STATIC FUNCTION Swap() AS STRING
        G.Fill("new")
        LET noise AS STRING = "noise" + STR(9)
        RETURN noise
    END FUNCTION
END CLASS

FUNCTION Take(text AS STRING) AS STRING
    PRINT G.Swap()
    RETURN text + "!"
END FUNCTION

FUNCTION TakeMaybe(text AS STRING OR NULL) AS STRING
    PRINT G.Swap()
    IF text IS STRING THEN RETURN text + "?"
    RETURN "null"
END FUNCTION

FUNCTION TakeNode(node AS Node) AS STRING
    PRINT G.Swap()
    RETURN node.text + node.pair[0]
END FUNCTION

FUNCTION TakeRegion(region AS INTEGER[]) AS INTEGER
    PRINT G.Swap()
    RETURN region[0]
END FUNCTION

FUNCTION Join(a AS STRING, b AS STRING) AS STRING
    RETURN a + "," + b
END FUNCTION

FUNCTION Zero() AS INTEGER
    PRINT G.Swap()
    RETURN 0
END FUNCTION

"#;

/// Runs `PLACES` with `body` as `Start` on both backends.
fn prints(body: &str, expected: &str) {
    let folder = TestDir::new("kept-operands").expect("a folder");
    let program = folder.join("program.bn");
    let text =
        format!("{PLACES}FUNCTION Start() AS VOID\n    G.Fill(\"old\")\n{body}\nEND FUNCTION\n");
    std::fs::write(&program, text).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc()
        .arg(&program)
        .arg("-o")
        .arg(&artifact)
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let ran: [(&str, Output); 2] = [
        (
            "bni",
            bni().arg("run").arg(&program).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run the program"),
        ),
    ];
    for (backend, output) in ran {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected,
            "{backend}: {output:?}"
        );
        assert!(output.status.success(), "{backend}: {output:?}");
    }
}

#[test]
fn an_argument_outlives_the_place_it_was_read_from() {
    prints("    PRINT Take(G.text)", "noise9\nold1!\n");
    prints("    PRINT Take(G.items[0])", "noise9\nold3!\n");
    prints("    PRINT Take(G.node.text)", "noise9\nold1!\n");
    prints("    PRINT TakeMaybe(G.maybe)", "noise9\nold2?\n");
    prints("    PRINT TakeNode(G.node)", "noise9\nold1pold1\n");
    prints("    PRINT TakeRegion(G.region)", "noise9\n4\n");
}

#[test]
fn a_receiver_outlives_the_place_it_was_read_from() {
    prints("    PRINT G.node.Rename(\"+\")", "noise9\nold1+\n");
}

#[test]
fn an_operand_outlives_a_call_in_a_later_operand() {
    prints("    PRINT G.text + G.Swap()", "old1noise9\n");
    prints("    PRINT G.text, G.Swap()", "old1 noise9\n");
    prints("    PRINT G.text < G.Swap()", "FALSE\n");
    prints("    PRINT Join(G.items[0], G.Swap())", "old3,noise9\n");
    prints(
        "    LET both AS STRING[2] = [G.text, G.Swap()]\n    PRINT both[0], both[1]",
        "old1 noise9\n",
    );
    prints("    PRINT G.text[Zero()]", "noise9\no\n");
    prints("    PRINT G.region[Zero()]", "noise9\n4\n");
    prints("    PRINT G.node.pair[Zero()]", "noise9\npold1\n");
    prints("    G.text += G.Swap()\n    PRINT G.text", "old1noise9\n");
}

#[test]
fn a_place_outlives_a_call_in_the_value_it_receives() {
    prints(
        "    LET kept AS Node = G.node\n    G.node.text = G.Swap()\n    PRINT kept.text, G.node.text",
        "noise9 new1\n",
    );
    prints(
        "    G.node.text = G.Swap()\n    PRINT G.node.text",
        "new1\n",
    );
    prints(
        "    G.node.pair[1] = G.Swap()\n    PRINT G.node.pair[0]",
        "pnew1\n",
    );
    prints(
        "    G.region[0] = LEN(G.Swap())\n    PRINT G.region[0]",
        "6\n",
    );
}

#[test]
fn a_text_outlives_a_loop_that_replaces_it() {
    prints(
        "    FOR EACH letter IN G.text\n        PRINT letter, G.Swap()\n    END FOR",
        "o noise9\nl noise9\nd noise9\n1 noise9\n",
    );
    prints(
        "    LET word AS STRING = \"ab\" + STR(1)\n    FOR EACH letter IN word\n        word = \"changed\" + STR(2)\n        PRINT letter\n    END FOR",
        "a\nb\n1\n",
    );
}

/// The kept object goes at the end of the statement that kept it.
#[test]
fn a_kept_object_is_destroyed_once_after_its_statement() {
    let program = "CLASS Loud
    PUBLIC name AS STRING = \"\"
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name + STR(1)
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT \"~\" + SELF.name
    END FUNCTION
END CLASS
CLASS Box
    PUBLIC held AS Loud = NEW Loud(\"a\")
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Replace(old AS Loud) AS STRING
        SELF.held = NEW Loud(\"b\")
        PRINT \"replaced\"
        RETURN old.name
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET box AS Box = NEW Box()
    PRINT box.Replace(box.held)
    PRINT \"end\"
END FUNCTION
";
    let folder = TestDir::new("kept-object").expect("a folder");
    let source = folder.join("program.bn");
    std::fs::write(&source, program).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc().arg(&source).arg("-o").arg(&artifact).output();
    assert!(built.expect("run bnc").status.success());
    for output in [
        bni().arg("run").arg(&source).output().expect("run bni"),
        Command::new(&artifact).output().expect("run the program"),
    ] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            "replaced\na1\n~a1\nend\n~b1\n",
            "{output:?}"
        );
    }
}

/// Runs a whole program on both backends.
fn program_prints(program: &str, expected: &str) {
    let folder = TestDir::new("kept-values").expect("a folder");
    let source = folder.join("program.bn");
    std::fs::write(&source, program).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc().arg(&source).arg("-o").arg(&artifact).output();
    let built = built.expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    for (backend, output) in [
        (
            "bni",
            bni().arg("run").arg(&source).output().expect("run bni"),
        ),
        (
            "bnc",
            Command::new(&artifact).output().expect("run the program"),
        ),
    ] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            expected,
            "{backend}: {output:?}"
        );
    }
}

/// A vector and a `STRUCT` in every kind of place, and functions that change
/// the place while they hold the value.
const VALUES: &str = r#"STRUCT Pair
    n AS INTEGER = 1
    text AS STRING = "s"
    items AS INTEGER[3] = [1, 2, 3]
END STRUCT

CLASS Box
    PUBLIC items AS INTEGER[3] = [1, 2, 3]
    PUBLIC pair AS Pair
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION First(items AS INTEGER[]) AS INTEGER
        SELF.items[0] = 50
        RETURN items[0]
    END FUNCTION
    PUBLIC FUNCTION Text(pair AS Pair) AS STRING
        SELF.pair.text = "new" + STR(1)
        SELF.pair.n = 7
        RETURN pair.text + STR(pair.n)
    END FUNCTION
END CLASS

CLASS G
    PUBLIC STATIC items AS INTEGER[3] = [1, 2, 3]
    PUBLIC STATIC pair AS Pair
    PUBLIC STATIC box AS Box = NEW Box()
    PUBLIC STATIC FUNCTION Change() AS INTEGER
        G.items[1] = 60
        G.pair.n = 8
        G.box = NEW Box()
        G.box.items[1] = 70
        RETURN 0
    END FUNCTION
    PUBLIC STATIC FUNCTION Second(items AS INTEGER[]) AS INTEGER
        LET done AS INTEGER = G.Change()
        RETURN items[1] + done
    END FUNCTION
    PUBLIC STATIC FUNCTION Number(pair AS Pair) AS INTEGER
        LET done AS INTEGER = G.Change()
        RETURN pair.n + done
    END FUNCTION
END CLASS

"#;

fn values_print(body: &str, expected: &str) {
    program_prints(
        &format!(
            "{VALUES}FUNCTION Start() AS VOID\n    LET box AS Box = NEW Box()\n{body}\nEND FUNCTION\n"
        ),
        expected,
    );
}

#[test]
fn a_function_never_sees_its_argument_change() {
    values_print("    PRINT box.First(box.items), box.items[0]", "1 50\n");
    values_print(
        "    box.pair.text = \"old\" + STR(2)\n    PRINT box.Text(box.pair), box.pair.text, box.pair.n",
        "old21 new1 7\n",
    );
    values_print("    PRINT G.Second(G.items), G.items[1]", "2 60\n");
    values_print("    PRINT G.Number(G.pair), G.pair.n", "1 8\n");
    values_print("    PRINT G.Second(G.box.items), G.box.items[1]", "2 70\n");
    values_print("    PRINT G.Number(G.box.pair)", "1\n");
    values_print("    PRINT G.items[1 + G.Change()], G.items[1]", "2 60\n");
}

/// 0.7.md, "Control flow": the source of `FOR EACH` is evaluated once.
#[test]
fn a_loop_visits_what_its_source_held_at_the_start() {
    let one_two_three = "1\n2\n3\n";
    for body in [
        "    LET items AS INTEGER[3] = [1, 2, 3]\n    FOR EACH x IN items\n        items[2] = 10\n        PRINT x\n    END FOR",
        "    LET items AS INTEGER[3] = [1, 2, 3]\n    FOR EACH x IN items\n        IF x = 1 THEN items = [7, 8, 9]\n        PRINT x\n    END FOR",
        "    LET items AS INTEGER[3] = [1, 2, 3]\n    LET n AS INTEGER = 0\n    FOR EACH x IN items\n        n = items[2]++\n        PRINT x\n    END FOR",
        "    LET pair AS Pair\n    FOR EACH x IN pair.items\n        pair.items[2] = 10\n        PRINT x\n    END FOR",
        "    FOR EACH x IN box.items\n        box.items[2] = 10\n        PRINT x\n    END FOR",
        "    LET other AS Box = box\n    FOR EACH x IN box.items\n        other.items[2] = 10\n        PRINT x\n    END FOR",
        "    FOR EACH x IN G.items\n        G.items[2] = 10\n        PRINT x\n    END FOR",
        "    FOR EACH x IN G.box.items\n        PRINT x + G.Change()\n    END FOR",
    ] {
        values_print(body, one_two_three);
    }
    values_print(
        "    LET words AS STRING[2] = [\"a\" + STR(1), \"b\" + STR(1)]\n    FOR EACH word IN words\n        words[1] = \"changed\" + STR(1)\n        PRINT word\n    END FOR\n    PRINT words[1]",
        "a1\nb1\nchanged1\n",
    );
    values_print(
        "    LET rows AS INTEGER[2][2] = [[1, 2], [3, 4]]\n    FOR EACH x IN rows\n        rows[1][1] = 9\n        PRINT x\n        IF x = 3 THEN EXIT FOR\n    END FOR\n    PRINT rows[1][1]",
        "1\n2\n3\n9\n",
    );
}

/// The loop runs many times over a copy: each one ends before the next.
#[test]
fn the_copies_of_a_loop_end_with_it() {
    values_print(
        "    LET total AS INTEGER = 0
    FOR i = 1 TO 300
        LET words AS STRING[2] = [\"a\" + STR(i), \"b\" + STR(i)]
        FOR EACH word IN words
            words[1] = \"c\" + STR(i)
            IF i % 2 = 0 THEN CONTINUE FOR
            total += LEN(word)
        END FOR
        WHILE G.Number(G.pair) < 0
        END WHILE
        total += G.Second(G.items) * 0
    END FOR
    PRINT total",
        "1090\n",
    );
}

#[test]
fn a_store_below_an_object_in_a_static_field_reaches_the_object() {
    program_prints(
        "CLASS Node
    PUBLIC text AS STRING = \"a\"
    PUBLIC n AS INTEGER = 1
    PUBLIC items AS INTEGER[2] = [1, 2]
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
CLASS Deep
    PUBLIC node AS Node = NEW Node()
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
CLASS G
    PUBLIC STATIC node AS Node = NEW Node()
    PUBLIC STATIC deep AS Deep = NEW Deep()
END CLASS
FUNCTION Start() AS VOID
    G.node.text = \"z\"
    G.node.n = 5
    G.node.n += 1
    G.node.n++
    G.node.items[0] = 9
    G.deep.node.n = 7
    LET same AS Node = G.node
    PRINT G.node.text, G.node.n, G.node.items[0], G.node.items[1], G.deep.node.n, same.text
END FUNCTION
",
        "z 7 9 2 7 z\n",
    );
}

/// 0.7.md, "Expressions": operands are evaluated from left to right, so an
/// increment does not reach a vector or a `STRUCT` read before it.
#[test]
fn an_increment_does_not_change_an_operand_already_read() {
    program_prints(
        "STRUCT Pair
    n AS INTEGER = 1
    items AS INTEGER[2] = [1, 2]
END STRUCT
FUNCTION First(v AS INTEGER[], k AS INTEGER) AS INTEGER
    RETURN v[0] * 100 + k
END FUNCTION
FUNCTION Number(p AS Pair, k AS INTEGER) AS INTEGER
    RETURN p.n * 100 + k
END FUNCTION
FUNCTION Start() AS VOID
    LET v AS INTEGER[2] = [1, 2]
    PRINT First(v, v[0]++), v[0]
    LET p AS Pair
    PRINT Number(p, p.n++), p.n
    PRINT First(p.items, p.items[0]++), p.items[0]
    PRINT v[v[0]++ - 2], v[0]
END FUNCTION
",
        "101 2\n101 2\n101 2\n2 3\n",
    );
}

/// A text or a `STRUCT` that goes on inside a literal, a result or an
/// alternative has the same guarantee.
#[test]
fn a_value_inside_a_literal_outlives_its_place() {
    program_prints(
        r#"STRUCT Pair
    text AS STRING = "s"
    n AS INTEGER = 1
END STRUCT
CLASS G
    PUBLIC STATIC s AS STRING = "x"
    PUBLIC STATIC pair AS Pair
    PUBLIC STATIC maybe AS STRING OR NULL = NULL
    PUBLIC STATIC FUNCTION Swap() AS STRING
        G.s = "new" + STR(2)
        G.pair.text = "new" + STR(3)
        G.maybe = "new" + STR(4)
        LET noise AS STRING = "noise" + STR(9)
        RETURN "r"
    END FUNCTION
    PUBLIC STATIC FUNCTION Look(v AS STRING[]) AS STRING
        LET r AS STRING = G.Swap()
        RETURN v[0] + r
    END FUNCTION
    PUBLIC STATIC FUNCTION LookPair(p AS Pair) AS STRING
        LET r AS STRING = G.Swap()
        RETURN p.text + r
    END FUNCTION
    PUBLIC STATIC FUNCTION LookMaybe(p AS STRING OR NULL) AS STRING
        LET r AS STRING = G.Swap()
        IF p IS STRING THEN RETURN p + r
        RETURN "null"
    END FUNCTION
END CLASS
FUNCTION Get() AS Pair
    RETURN G.pair
END FUNCTION
FUNCTION Start() AS VOID
    G.s = "old" + STR(1)
    PRINT G.Look([G.s, "a"])
    G.s = "old" + STR(1)
    PRINT G.LookPair([G.s, 2])
    G.pair.text = "old" + STR(5)
    PRINT G.LookPair(Get())
    G.maybe = "old" + STR(6)
    PRINT G.LookMaybe(G.maybe)
    G.s = "old" + STR(7)
    LET v AS STRING[2] = [G.s, G.Swap()]
    PRINT v[0], v[1]
    G.s = "old" + STR(8)
    PRINT G.s = G.Swap(), G.s
END FUNCTION
"#,
        "old1r\nold1r\nold5r\nold6r\nold7 r\nFALSE new2\n",
    );
}

/// The body changes the source only through a call, wherever the call is.
#[test]
fn a_loop_keeps_its_source_when_any_statement_of_its_body_calls() {
    for call in [
        "        IF G.Change() = 0 THEN PRINT \"-\"",
        "        IF x > 0 THEN\n            LET a AS INTEGER = G.Change()\n            PRINT \"-\"\n        END IF",
        "        WHILE G.Change() > 0\n        END WHILE\n        PRINT \"-\"",
        "        REPEAT\n            PRINT \"-\"\n        UNTIL G.Change() = 0\n        END REPEAT",
        "        FOR i = 1 TO 1 + G.Change()\n            PRINT \"-\"\n        END FOR",
        "        FOR EACH y IN [G.Change()]\n            PRINT \"-\"\n        END FOR",
        "        LET [a, b] = [G.Change(), 1]\n        PRINT \"-\"",
        "        LET s AS INTEGER = LEN([G.Change()]) + -G.Change()\n        PRINT \"-\"",
        "        LET f AS FLOAT = G.Change() AS FLOAT\n        PRINT \"-\"",
        "        LET made AS Changer = NEW Changer()\n        PRINT \"-\"",
    ] {
        program_prints(
            &format!(
                "{VALUES}CLASS Changer
    PUBLIC FUNCTION CONSTRUCTOR()
        PRINT G.Change()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    FOR EACH x IN G.items
{call}
        PRINT x
    END FOR
END FUNCTION
"
            ),
            &if call.contains("NEW Changer") {
                "0\n-\n1\n0\n-\n2\n0\n-\n3\n".to_owned()
            } else {
                "-\n1\n-\n2\n-\n3\n".to_owned()
            },
        );
    }
}

/// The index is evaluated after the object it goes into.
#[test]
fn a_store_goes_to_the_object_its_place_named_first() {
    values_print(
        "    LET old AS Box = G.box
    G.box.items[2 + G.Change()] = 33
    PRINT old.items[2], G.box.items[2]
    old = G.box
    G.box.pair.items[1 + G.Change()] = 44
    PRINT old.pair.items[1], G.box.pair.items[1]
    old = G.box
    G.box.items[2 + G.Change()] += 5
    PRINT old.items[2], G.box.items[2]",
        "33 3\n44 2\n8 3\n",
    );
}

/// 0.7.md, "Evaluation order": the place, then its indices from left to right,
/// then the value.
#[test]
fn a_store_evaluates_its_place_before_the_value() {
    program_prints(
        r#"CLASS Node
    PUBLIC n AS INTEGER = 1
    PUBLIC items AS INTEGER[2][2] = [[1, 2], [3, 4]]
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
CLASS Box
    PUBLIC node AS Node = NEW Node()
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION Swap(v AS INTEGER) AS INTEGER
        SELF.node = NEW Node()
        RETURN v
    END FUNCTION
    PUBLIC FUNCTION Mine() AS VOID
        LET old AS Node = SELF.node
        SELF.node.n = SELF.Swap(8)
        PRINT "self", old.n, SELF.node.n
    END FUNCTION
END CLASS
CLASS G
    PUBLIC STATIC box AS Box = NEW Box()
END CLASS
FUNCTION Say(v AS INTEGER) AS INTEGER
    PRINT "i", v
    RETURN v
END FUNCTION
FUNCTION Start() AS VOID
    LET m AS INTEGER[2][2] = [[1, 2], [3, 4]]
    m[Say(0)][Say(1)] = Say(9)
    PRINT m[0][1]
    LET box AS Box = NEW Box()
    LET old AS Node = box.node
    box.node.n = box.Swap(7)
    PRINT "value", old.n, box.node.n
    old = box.node
    box.node.items[box.Swap(1)][0] = 5
    PRINT "index", old.items[1][0], box.node.items[1][0]
    old = G.box.node
    G.box.node.n = G.box.Swap(6)
    PRINT "static", old.n, G.box.node.n
    old = box.node
    box.node.n += box.Swap(7)
    PRINT "compound", old.n, box.node.n
    box.Mine()
    PRINT m[Say(1)][Say(0)]
END FUNCTION
"#,
        "i 0\ni 1\ni 9\n9\nvalue 7 1\nindex 5 3\nstatic 6 1\ncompound 8 1\nself 8 1\ni 1\ni 0\n3\n",
    );
}

/// A `STATIC` field of a class of another module is the one that module reads.
#[test]
fn a_store_reaches_a_static_field_of_an_imported_class() {
    let folder = TestDir::new("imported-static").expect("a folder");
    let source = folder.join("main.bn");
    std::fs::write(folder.join("Lib.bn"), LIB).expect("write the module");
    std::fs::write(&source, IMPORTER).expect("write the program");
    let artifact = folder.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = bnc().arg(&source).arg("-o").arg(&artifact).output();
    let built = built.expect("run bnc");
    assert!(built.status.success(), "bnc: {built:?}");
    let interpreted = bni().arg("run").arg(&source).output().expect("run bni");
    let compiled = Command::new(&artifact).output().expect("run the program");
    for (backend, output) in [("bni", interpreted), ("bnc", compiled)] {
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            "5 b1 5 6\n5 b1 5 6 70\n8 4\n",
            "{backend}: {output:?}"
        );
    }
}

const LIB: &str = r#"EXPORT CLASS Node
    PUBLIC n AS INTEGER = 1
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
EXPORT CLASS H
    PUBLIC STATIC items AS INTEGER[2] = [1, 2]
    PUBLIC STATIC n AS INTEGER = 0
    PUBLIC STATIC text AS STRING = "a"
    PUBLIC STATIC node AS Node = NEW Node()
    PUBLIC STATIC FUNCTION Show() AS VOID
        PRINT H.n, H.text, H.items[1], H.node.n
    END FUNCTION
END CLASS
EXPORT CLASS Sub EXTENDS H
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
"#;

const IMPORTER: &str = r#"IMPORT Lib AS L
CLASS H
    PUBLIC STATIC n AS INTEGER = 70
END CLASS
FUNCTION F(v AS INTEGER) AS INTEGER
    L.H.n = v
    RETURN v
END FUNCTION
FUNCTION Start() AS VOID
    L.H.n = 3
    L.H.n += 1
    L.H.n++
    L.H.text = "b" + STR(1)
    L.H.items[1] = 5
    L.H.node.n = 6
    L.H.Show()
    PRINT L.H.n, L.H.text, L.H.items[1], L.H.node.n, H.n
    L.H.items[F(1)] = F(8)
    L.H.n = F(3) + 1
    PRINT L.H.items[1], L.H.n
END FUNCTION
"#;
