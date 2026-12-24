// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `STOP` in a `DESTRUCTOR` that a release the program does not write runs
//! (0.7.md, "`STOP`"): the program ends with that code, and every running
//! function still releases its locals.

use super::parity_regressions::run_inline_arc_parity;

/// `Item(name, code)`: its `DESTRUCTOR` prints the name and, for a code other
/// than 0, stops with it. `Tell` makes the `DESTRUCTOR` call a function of the
/// program, which checks for a `STOP` of its own.
const ITEM: &str = r#"
FUNCTION Tell(name AS STRING) AS INTEGER
    PRINT "drop", name
    RETURN 0
END FUNCTION

CLASS Item
    PRIVATE name AS STRING
    PRIVATE code AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING, code AS INTEGER)
        SELF.name = name
        SELF.code = code
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        LET told AS INTEGER = Tell(SELF.name)
        IF SELF.code + told > 0 THEN
            STOP SELF.code
        END IF
    END FUNCTION
END CLASS

CLASS Holder
    PRIVATE inner AS Item = NEW Item("inner", 0)
    PRIVATE last AS Item = NEW Item("last", 7)
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Use(item AS Item) AS BOOLEAN
    RETURN TRUE
END FUNCTION
"#;

/// The three modes run `functions` and the statements `start`, print
/// `expected`, and end with status 7.
fn stops(functions: &str, start: &str, expected: &str) {
    let source = format!("{ITEM}\n{functions}\nFUNCTION Start() AS VOID\n{start}\nEND FUNCTION\n");
    for (mode, output) in run_inline_arc_parity("destructor-stop", &source) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout, expected, "{mode}: {start}");
        assert_eq!(output.status.code(), Some(7), "{mode}: {start}");
    }
}

#[test]
fn a_store_over_the_last_reference() {
    stops(
        "",
        r#"    LET kept AS Item = NEW Item("kept", 0)
    LET item AS Item OR NULL = NEW Item("stored over", 7)
    item = NULL
    PRINT "went on""#,
        "drop stored over\ndrop kept\n",
    );
}

#[test]
fn the_end_of_a_block() {
    stops(
        "",
        r#"    LET kept AS Item = NEW Item("kept", 0)
    IF TRUE THEN
        LET first AS Item = NEW Item("first", 0)
        LET second AS Item = NEW Item("second", 7)
    END IF
    PRINT "went on""#,
        "drop second\ndrop first\ndrop kept\n",
    );
}

#[test]
fn a_temporary_of_a_call_a_condition_and_a_short_circuit() {
    for statement in [
        r#"    Use(NEW Item("temporary", 7))"#,
        r#"    LET used AS BOOLEAN = Use(NEW Item("temporary", 7)) AND Use(NEW Item("not made", 0))"#,
        r#"    LET used AS BOOLEAN = TRUE AND Use(NEW Item("temporary", 7))"#,
        r#"    IF Use(NEW Item("temporary", 7)) THEN
        PRINT "branch"
    END IF"#,
    ] {
        stops(
            "",
            &format!(
                "    LET kept AS Item = NEW Item(\"kept\", 0)\n{statement}\n    PRINT \"went on\""
            ),
            "drop temporary\ndrop kept\n",
        );
    }
}

#[test]
fn a_field_of_a_released_object() {
    stops(
        "",
        r#"    LET holder AS Holder OR NULL = NEW Holder()
    holder = NULL
    PRINT "went on""#,
        "drop last\ndrop inner\n",
    );
}

#[test]
fn a_local_of_a_function_that_returns_an_object() {
    stops(
        r#"FUNCTION Make() AS Item
    LET made AS Item = NEW Item("made", 0)
    LET local AS Item = NEW Item("local", 7)
    RETURN made
END FUNCTION
"#,
        r#"    LET kept AS Item = NEW Item("kept", 0)
    LET item AS Item = Make()
    PRINT "went on""#,
        "drop local\ndrop made\ndrop kept\n",
    );
}

#[test]
fn the_end_of_start() {
    stops(
        "",
        r#"    LET kept AS Item = NEW Item("kept", 0)
    LET item AS Item = NEW Item("item", 7)
    PRINT "end""#,
        "end\ndrop item\ndrop kept\n",
    );
}

#[test]
fn the_vector_and_the_locals_of_a_loop() {
    stops(
        "",
        r#"    FOR EACH item AS Item IN [NEW Item("one", 0), NEW Item("two", 7)]
        PRINT "body"
    END FOR
    PRINT "went on""#,
        "body\nbody\ndrop one\ndrop two\n",
    );
    for exit in ["EXIT FOR", "CONTINUE FOR"] {
        stops(
            "",
            &format!(
                r#"    LET kept AS Item = NEW Item("kept", 0)
    FOR n AS INTEGER = 1 TO 2
        LET item AS Item = NEW Item("item", 7)
        IF n > 0 THEN
            {exit}
        END IF
        PRINT "body"
    END FOR
    PRINT "went on""#
            ),
            "drop item\ndrop kept\n",
        );
    }
}
