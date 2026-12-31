// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Indexing a value whose type is an alternative with pointer members: only
//! `POINTER TO T OR NULL` indexes before an `IS` test narrows it.

use crate::support;
use std::{fs, time::Duration};

const TIME_LIMIT: Duration = Duration::from_secs(60);

/// A program refused by the checker: the text of the indexed value that the
/// diagnostic points at is `blamed`, on the only line marked `// here`.
struct Refusal {
    label: &'static str,
    source: &'static str,
    blamed: &'static str,
}

const REFUSALS: &[Refusal] = &[
    Refusal {
        label: "field-write",
        source: r"CLASS Box
    PUBLIC cells AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET box AS Box = NEW Box()
    PRINT 1
    IF box.cells IS POINTER TO INTEGER[] THEN
        box.cells[0] = 4 // here
    END IF
END FUNCTION
",
        blamed: "box.cells",
    },
    Refusal {
        label: "field-read",
        source: r#"CLASS Box
    PUBLIC cells AS POINTER TO INTEGER[] OR Error = NEW Error("B", 1000000, "op", "msg", "c")

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET box AS Box = NEW Box()
    PRINT box.cells[2] // here
END FUNCTION
"#,
        blamed: "box.cells",
    },
    Refusal {
        label: "static-write",
        source: r"CLASS Holder
    PUBLIC STATIC cells AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]
END CLASS

FUNCTION Start() AS VOID
    Holder.cells[1] = 7 // here
END FUNCTION
",
        blamed: "Holder.cells",
    },
    Refusal {
        label: "local-write",
        source: r"FUNCTION Start() AS VOID
    LET cells AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]
    cells[1] = 7 // here
END FUNCTION
",
        blamed: "cells",
    },
    Refusal {
        label: "two-regions",
        source: r"FUNCTION Start() AS VOID
    LET cells AS POINTER TO INT64[] OR POINTER TO BYTE[] OR NULL = NEW BYTE[9]
    cells[8] = 7 // here
END FUNCTION
",
        blamed: "cells",
    },
    Refusal {
        label: "narrowed-to-two-regions",
        source: r"FUNCTION Start() AS VOID
    LET cells AS POINTER TO INT64[] OR POINTER TO BYTE[] OR Error = NEW BYTE[9]
    IF cells IS Error THEN
        STOP 1
    END IF
    PRINT cells[8] // here
END FUNCTION
",
        blamed: "cells",
    },
    Refusal {
        label: "region-null-or-error",
        source: r"FUNCTION Start() AS VOID
    LET cells AS POINTER TO INTEGER[] OR NULL OR Error = NEW INTEGER[2]
    PRINT cells[0] // here
END FUNCTION
",
        blamed: "cells",
    },
    Refusal {
        label: "opaque-or-null",
        source: r"FUNCTION Start() AS VOID
    LET cells AS POINTER TO VOID OR NULL = NULL
    PRINT cells[0] // here
END FUNCTION
",
        blamed: "cells",
    },
    Refusal {
        label: "loop-ends-the-narrowing",
        source: r#"FUNCTION Start() AS VOID
    LET cells AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]
    IF cells IS POINTER TO INTEGER[] THEN
        FOR i AS INTEGER = 0 TO 1
            cells[1] = 1094795585 // here
            cells = NEW Error("B", 1000, "op", "msg", "c")
        END FOR
    END IF
END FUNCTION
"#,
        blamed: "cells",
    },
];

#[test]
fn an_alternative_that_may_hold_no_region_is_refused_before_it_runs() {
    let mut failures = Vec::new();
    for refusal in REFUSALS {
        let directory = support::TestDir::new(refusal.label).expect("create directory");
        let source = directory.join("main.bn");
        fs::write(&source, refusal.source).expect("write program");
        let artifact = directory.join("main.out");
        let (line, text) = refusal
            .source
            .lines()
            .enumerate()
            .find(|(_, text)| text.ends_with("// here"))
            .expect("the marked line");
        let column = text.find(refusal.blamed).expect("the blamed text");
        let position = format!(":{}:{}", line + 1, column + 1);
        let mut run = support::bni();
        run.arg("run").arg(&source);
        let mut compile = support::bnc();
        compile.arg(&source).arg("-o").arg(&artifact);
        let mut dynamic = support::bnc();
        dynamic.arg("--dynamic-libraries").arg(&source);
        dynamic.arg("-o").arg(&artifact);
        for (mode, command) in [
            ("bni", &mut run),
            ("bnc", &mut compile),
            ("bnc --dynamic-libraries", &mut dynamic),
        ] {
            let mut output = support::run(command, None, TIME_LIMIT).expect("run");
            output.accept_expected_status();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let refused = output.status.code() == Some(1)
                && output.stdout.is_empty()
                && !artifact.exists()
                && stderr.contains("TYPE_MISMATCH")
                && stderr.contains(&position);
            if !refused {
                failures.push(format!(
                    "{} on {mode} at {position}: {stderr}",
                    refusal.label
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const NARROWED_PROGRAM: &str = r#"CLASS Box
    PUBLIC cells AS POINTER TO INT64[] OR POINTER TO BYTE[] OR Error = NEW BYTE[3]
    PUBLIC STATIC shared AS POINTER TO INTEGER[] OR Error = NEW INTEGER[2]

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Make(kind AS INTEGER) AS POINTER TO INT64[] OR POINTER TO BYTE[] OR NULL OR Error
    IF kind = 0 THEN
        RETURN NEW INT64[2]
    END IF
    IF kind = 1 THEN
        RETURN NEW BYTE[4]
    END IF
    IF kind = 2 THEN
        RETURN NULL
    END IF
    RETURN NEW Error("KIND", kind, "Make", "no such kind", "kind")
END FUNCTION

FUNCTION Start() AS VOID
    LET guard AS BYTE[4] = [1, 2, 3, 4]
    LET box AS Box = NEW Box()
    IF box.cells IS POINTER TO BYTE[] AS bytes THEN
        FOR i AS INTEGER = 0 TO 2
            bytes[i] = (i + 7) AS BYTE
        END FOR
    END IF
    IF box.cells IS POINTER TO BYTE[] AS again THEN
        PRINT LEN(again), again[0], again[2]
    END IF
    IF Box.shared IS POINTER TO INTEGER[] AS cells THEN
        cells[1] = 9
    END IF
    IF Box.shared IS POINTER TO INTEGER[] AS cells THEN
        PRINT cells[0], cells[1]
    END IF
    FOR kind AS INTEGER = 0 TO 3
        LET value AS POINTER TO INT64[] OR POINTER TO BYTE[] OR NULL OR Error = Make(kind)
        IF value IS POINTER TO INT64[] THEN
            value[1] = 5000000000
            PRINT "wide", value[0], value[1]
        ELSE IF value IS POINTER TO BYTE[] THEN
            value[3] = 200
            PRINT "bytes", value[0], value[3]
        ELSE IF value IS NULL THEN
            PRINT "null"
        ELSE
            PRINT "error", value.Code
        END IF
    END FOR
    PRINT guard
    LET maybe AS POINTER TO INTEGER[] OR NULL OR Error = NEW INTEGER[2]
    IF maybe IS NOT Error THEN
        maybe[1] = 6
        PRINT maybe[0], maybe[1]
    END IF
END FUNCTION
"#;

const NARROWED_OUTPUT: &str = "\
3 7 9
0 9
wide 0 5000000000
bytes 0 200
null
error 3
[1, 2, 3, 4]
0 6
";

#[test]
fn a_narrowed_alternative_indexes_the_region_it_holds() {
    let label = "narrowed-pointer-alternative";
    support::assert_all_print(label, NARROWED_PROGRAM, NARROWED_OUTPUT);
    #[cfg(unix)]
    {
        use crate::support::matrix::{Cell, leak_failures, sanitizer_failures};
        let cell = |source: &str, expected: &str| Cell {
            name: label.to_owned(),
            source: source.to_owned(),
            expected: expected.to_owned(),
        };
        let whole = cell(NARROWED_PROGRAM, NARROWED_OUTPUT);
        let mut failures = sanitizer_failures(&[whole], "narrowed-pointer-alternative-asan");
        // What a `STATIC` holds is not released: the search for leaks runs
        // on the same program with the field in an object.
        let source = NARROWED_PROGRAM
            .replace("PUBLIC STATIC shared", "PUBLIC shared")
            .replace("Box.shared", "box.shared");
        assert_ne!(source, NARROWED_PROGRAM);
        let owned = cell(&source, NARROWED_OUTPUT);
        failures.extend(leak_failures(&[owned], "narrowed-pointer-alternative-lsan"));
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
