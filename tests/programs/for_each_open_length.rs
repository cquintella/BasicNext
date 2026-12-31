// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `FOR EACH` over a vector whose length is known only at run time: an open
//! parameter or a computed dimension (0.7.md, "Control flow", "Vectors"). The
//! loop visits what the vector held when it began, whatever the body writes.

use super::support::{TestDir, assert_all_print, assert_all_stop, bni, run};
use std::time::Duration;

fn start(body: &str) -> String {
    format!("FUNCTION Start() AS VOID\n{body}END FUNCTION\n")
}

#[test]
fn an_open_parameter_gives_every_element() {
    assert_all_print(
        "each-open",
        &format!(
            "FUNCTION Sum(v AS INTEGER[]) AS INTEGER\n    LET total AS INTEGER = 0\n    \
             FOR EACH x IN v\n        total = total + x\n    END FOR\n    RETURN total\nEND FUNCTION\n\n\
             FUNCTION Join(v AS STRING[][2]) AS STRING\n    LET text AS STRING = \"\"\n    \
             FOR EACH x AS STRING IN v\n        text = text + x\n    END FOR\n    RETURN text\nEND FUNCTION\n\n{}",
            start(
                "    LET n AS INTEGER = 3\n    LET none AS INTEGER[0]\n    LET made AS INTEGER[n]\n    \
                 made[2] = 9\n    LET rows AS STRING[2][2] = [[\"a\", \"b\"], [\"c\", \"d\"]]\n    \
                 PRINT Sum([1, 2, 3]), Sum(none), Sum(made), Join(rows)\n"
            )
        ),
        "6 0 9 abcd\n",
    );
}

#[test]
fn the_body_does_not_change_the_elements_still_to_come() {
    assert_all_print(
        "each-changed",
        &start(
            "    LET n AS INTEGER = 3\n    LET v AS INTEGER[n]\n    LET i AS INTEGER = 0\n    \
             FOR EACH x IN v\n        v[2] = 7\n        i++\n        PRINT x, i\n    END FOR\n    \
             PRINT v[2]\n    LET s AS STRING[n]\n    s[0] = \"a\" + \"b\"\n    s[1] = \"c\" + \"d\"\n    \
             FOR EACH t IN s\n        s[1] = \"new\" + t\n        PRINT \"[\" + t + \"]\"\n    END FOR\n    \
             PRINT s[1]\n",
        ),
        "0 1\n0 2\n0 3\n7\n[ab]\n[cd]\n[]\nnew\n",
    );
}

/// A copy of a `STRUCT` does not run the initializers of its fields again, and
/// it owns the vectors and the objects of its fields.
#[test]
fn the_kept_structs_are_copies_and_run_no_initializer() {
    let types = "CLASS Box\n    PUBLIC n AS INTEGER\n\n    \
         PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)\n        SELF.n = n\n    END FUNCTION\n\n    \
         PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"end\", SELF.n\n    END FUNCTION\nEND CLASS\n\n\
         FUNCTION Made() AS INTEGER\n    PRINT \"made\"\n    RETURN 1\nEND FUNCTION\n\n\
         STRUCT Pair\n    a AS INTEGER = Made()\n    list AS INTEGER[2]\n    \
         held AS Box OR NULL = NULL\nEND STRUCT\n\n";
    let loop_over = |vector: &str, first: &str| {
        start(&format!(
            "    LET n AS INTEGER = 2\n    LET v AS {vector}\n    {first}.held = NEW Box(1)\n    \
             {first}.list[1] = 5\n    FOR EACH p IN v\n        {first}.held = NULL\n        \
             {first}.list[1] = 6\n        {first}.a = 8\n        PRINT p.a, p.list[1], p.held IS Box\n    \
             END FOR\n    PRINT \"after\", {first}.a, {first}.list[1]\n"
        ))
    };
    assert_all_print(
        "each-structs",
        &format!("{types}{}", loop_over("Pair[n]", "v[0]")),
        "made\nmade\n1 5 TRUE\n1 0 FALSE\nend 1\nafter 8 6\n",
    );
    assert_all_print(
        "each-rows",
        &format!("{types}{}", loop_over("Pair[n][2]", "v[0][0]")),
        "made\nmade\nmade\nmade\n1 5 TRUE\n1 0 FALSE\n1 0 FALSE\n1 0 FALSE\nend 1\nafter 8 6\n",
    );
}

/// Every way out of the loop, and the loop run again by an outer one.
#[test]
fn a_kept_vector_ends_with_its_loop() {
    assert_all_print(
        "each-exits",
        &format!(
            "FUNCTION First(n AS INTEGER) AS STRING\n    LET v AS STRING[n]\n    \
             v[0] = \"x\" + \"y\"\n    FOR EACH t IN v\n        v[0] = \"z\"\n        RETURN t\n    \
             END FOR\n    RETURN \"none\"\nEND FUNCTION\n\n{}",
            start(
                "    LET n AS INTEGER = 2\n    LET v AS STRING[n]\n    \
                 FOR round AS INTEGER = 1 TO 3\n        FOR EACH t IN v\n            \
                 v[0] = v[0] + \"a\"\n            FOR EACH u IN v\n                v[1] = u + \"b\"\n                \
                 CONTINUE FOR\n            END FOR\n            EXIT FOR\n        END FOR\n    END FOR\n    \
                 PRINT v[0], v[1], First(1)\n"
            )
        ),
        "aaa bbb xy\n",
    );
}

/// The index of an argument read before a later one changes the vector.
#[test]
fn an_argument_keeps_the_vector_that_was_read() {
    assert_all_print(
        "each-argument",
        &format!(
            "FUNCTION Show(v AS INTEGER[], n AS INTEGER) AS VOID\n    PRINT v[0], n\nEND FUNCTION\n\n{}",
            start(
                "    LET n AS INTEGER = 2\n    LET v AS INTEGER[n]\n    Show(v, ++v[0])\n    PRINT v[0]\n"
            )
        ),
        "0 1\n1\n",
    );
}

#[test]
fn a_stop_in_the_body_ends_the_program() {
    assert_all_stop(
        "each-stop",
        &start(
            "    LET n AS INTEGER = 2\n    LET v AS INTEGER[n]\n    FOR EACH x IN v\n        \
             v[1] = 3\n        PRINT x\n        PRINT v[LEN(v)]\n    END FOR\n",
        ),
        "0\n",
        "INDEX_OUT_OF_BOUNDS",
    );
}

/// Inner dimensions known only at run time: `bnc` refuses the type, so only
/// `bni` runs it.
#[test]
fn rows_of_a_length_known_at_run_time_are_visited_in_order() {
    let directory = TestDir::new("each-inner").expect("a directory");
    let source = directory.join("main.bn");
    let program = start(
        "    LET n AS INTEGER = 2\n    LET v AS INTEGER[n][n]\n    v[0][1] = 1\n    v[1][0] = 2\n    \
         FOR EACH x IN v\n        v[1][1] = 9\n        PRINT x\n    END FOR\n",
    );
    std::fs::write(&source, program).expect("the program");
    let output = run(bni().arg("run").arg(&source), None, Duration::from_secs(60)).expect("bni");
    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    assert_eq!(
        stdout,
        "0\n1\n2\n0\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// No path of the body comes to its end, and some go on with the next element.
#[test]
fn a_body_that_only_continues_visits_every_element() {
    assert_all_print(
        "each-continue",
        &start(
            "    LET v AS INTEGER[3] = [1, 2, 3]\n    FOR EACH x IN v\n        PRINT x\n        \
             CONTINUE FOR\n    END FOR\n    LET rows AS STRING[2][2] = [[\"a\", \"b\"], [\"c\", \"d\"]]\n    \
             FOR EACH t IN rows\n        IF t = \"c\" THEN\n            EXIT FOR\n        ELSE\n            \
             PRINT t\n            CONTINUE FOR\n        END IF\n    END FOR\n    \
             FOR EACH c IN \"xy\"\n        PRINT c\n        CONTINUE FOR\n    END FOR\n    \
             FOR EACH x IN v\n        PRINT x\n        EXIT FOR\n    END FOR\n",
        ),
        "1\n2\n3\na\nb\nx\ny\n1\n",
    );
}
