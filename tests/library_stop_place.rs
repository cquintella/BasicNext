// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Where a stop in the `DESTRUCTOR` of a library class is reported (`error.md`,
//! "Field stability and output"): at the place of the program that let the
//! object go, or at the program's call when a library member did.

#![allow(
    clippy::expect_used,
    clippy::panic,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/library_stops.rs"]
mod library_stops;

use library_stops::{Library, Stop};

/// A `Held` of 0 stops when it goes; `Box` keeps one and has no `DESTRUCTOR`.
const LIBRARY: Library = Library(
    "\
EXPORT CLASS Held
    PRIVATE divisor AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(divisor AS INTEGER)
        SELF.divisor = divisor
    END FUNCTION

    PUBLIC FUNCTION Divisor() AS INTEGER
        RETURN SELF.divisor
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        LET unused AS INTEGER = 10 DIV SELF.divisor
        SELF.divisor = unused
    END FUNCTION
END CLASS

EXPORT CLASS Box
    PRIVATE held AS Held

    PUBLIC FUNCTION CONSTRUCTOR(divisor AS INTEGER)
        SELF.held = NEW Held(divisor)
    END FUNCTION

    PUBLIC FUNCTION Divisor() AS INTEGER
        RETURN SELF.held.Divisor()
    END FUNCTION
END CLASS

EXPORT FUNCTION Visit(divisor AS INTEGER) AS INTEGER
    LET held AS Held = NEW Held(divisor)
    RETURN held.Divisor()
END FUNCTION

EXPORT FUNCTION Look(held AS Held) AS INTEGER
    RETURN held.Divisor()
END FUNCTION

EXPORT FUNCTION Call(action AS FUNCTION(INTEGER) AS INTEGER) AS INTEGER
    RETURN action(0)
END FUNCTION
",
);

/// A stop of [`LIBRARY`] at `main.bn:<line>:<column>`.
fn assert_stop(name: &str, program: &str, place: &str) {
    let stop = Stop {
        diagnostic: "DIVISION_BY_ZERO",
        place,
        label: "^ zero divisor",
    };
    LIBRARY.assert_stop(&format!("library-stop-place-{name}"), program, &stop);
}

/// `Start` calls `Work`, whose `body` begins in line 6.
fn in_work(declarations: &str, body: &str) -> String {
    format!(
        "IMPORT BNProbe AS P\n{declarations}\n\nFUNCTION Work() AS VOID\n    PRINT \"before\"\n{body}\
         END FUNCTION\n\nFUNCTION Start() AS VOID\n    Work()\n    PRINT \"after\"\nEND FUNCTION\n"
    )
}

#[test]
fn an_object_that_goes_at_the_end_of_its_scope() {
    let body = "    LET held AS P.Held = NEW P.Held(0)\n    LET seen AS INTEGER = held.Divisor()\n    seen = seen + 1\n";
    assert_stop("scope", &in_work("", body), "main.bn:6:5");
}

#[test]
fn an_object_another_value_replaces() {
    let body = "    LET held AS P.Held = NEW P.Held(0)\n    held = NEW P.Held(1)\n    LET seen AS INTEGER = held.Divisor()\n    seen = seen + 1\n";
    assert_stop("replaced", &in_work("", body), "main.bn:7:5");
}

#[test]
fn an_object_a_null_replaces() {
    let body = "    LET held AS P.Held OR NULL = NEW P.Held(0)\n    held = NULL\n";
    assert_stop("null", &in_work("", body), "main.bn:7:5");
}

#[test]
fn an_object_only_an_argument_holds() {
    let body = "    LET seen AS INTEGER = P.Look(NEW P.Held(0))\n    seen = seen + 1\n";
    assert_stop("argument", &in_work("", body), "main.bn:6:");
}

#[test]
fn objects_in_a_vector() {
    let body = "    LET held AS P.Held[2] = [NEW P.Held(1), NEW P.Held(0)]\n    LET seen AS INTEGER = held[0].Divisor()\n    seen = seen + 1\n";
    assert_stop("vector", &in_work("", body), "main.bn:6:5");
}

#[test]
fn an_object_inside_an_object_of_the_program() {
    let declarations = "\nCLASS Mine\n    PUBLIC held AS P.Held\n    PUBLIC FUNCTION CONSTRUCTOR()\n        SELF.held = NEW P.Held(0)\n    END FUNCTION\nEND CLASS";
    let body = "    LET mine AS Mine = NEW Mine()\n    LET seen AS INTEGER = mine.held.Divisor()\n    seen = seen + 1\n";
    // The field of the class lets it go.
    assert_stop("field", &in_work(declarations, body), "main.bn:4:5");
}

#[test]
fn an_object_inside_an_object_of_the_library() {
    let body = "    LET box AS P.Box = NEW P.Box(0)\n    LET seen AS INTEGER = box.Divisor()\n    seen = seen + 1\n";
    assert_stop("box", &in_work("", body), "main.bn:6:5");
}

#[test]
fn an_object_a_member_of_the_library_lets_go() {
    let body = "    LET seen AS INTEGER = P.Visit(0)\n    seen = seen + 1\n";
    assert_stop("member", &in_work("", body), "main.bn:6:");
}

#[test]
fn an_object_a_callback_of_the_program_lets_go() {
    let declarations = "\nFUNCTION Action(n AS INTEGER) AS INTEGER\n    LET held AS P.Held = NEW P.Held(n)\n    RETURN held.Divisor()\nEND FUNCTION";
    let body = "    LET seen AS INTEGER = P.Call(Action)\n    seen = seen + 1\n";
    assert_stop("callback", &in_work(declarations, body), "main.bn:4:5");
}

#[test]
fn an_object_in_a_static_field_replaced_by_a_new_value() {
    let declarations = "\nCLASS Shared\n    PUBLIC STATIC held AS P.Held OR NULL = NULL\nEND CLASS";
    let body = "    Shared.held = NEW P.Held(0)\n    Shared.held = NEW P.Held(1)\n";
    assert_stop(
        "static-replace",
        &in_work(declarations, body),
        "main.bn:10:5",
    );
}

#[test]
fn a_library_task_keeps_its_origin_after_the_public_call_returns() {
    Library(
        r"ASYNC FUNCTION Work(divisor AS INTEGER) AS INTEGER OR Error
    RETURN 10 DIV divisor
END FUNCTION

EXPORT FUNCTION Launch(divisor AS INTEGER) AS Task OR Error
    RETURN ASYNC(Work, divisor)
END FUNCTION
",
    )
    .assert_report(
        "library-task-origin",
        r#"IMPORT BNProbe AS Probe

FUNCTION Start() AS VOID
    LET task AS Task OR Error = Probe.Launch(0)
    PRINT "returned"
    IF task IS Task THEN
        LET result AS INTEGER OR Error = AWAIT(task, 1000)
        PRINT result IS Error
    END IF
END FUNCTION
"#,
        &Stop {
            diagnostic: "DIVISION_BY_ZERO",
            place: "main.bn:4:",
            label: "^ zero divisor",
        },
        0,
        "returned\nTRUE\n",
    );
}
