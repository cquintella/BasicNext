// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A literal vector or region length is any integer literal, and one above
//! the largest `INTEGER` is refused wherever a type is written.

use crate::support;
use std::{fs, time::Duration};

const PROGRAM: &str = r"STRUCT Grid
    cells AS INTEGER[0x2][0b11]
END STRUCT

CLASS Holder
    PUBLIC STATIC shared AS BYTE[1_0]
    PUBLIC own AS FLOAT[0X4]

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Second(v AS INTEGER[0x2]) AS INTEGER
    RETURN v[1]
END FUNCTION

FUNCTION Make() AS INTEGER[0b10]
    RETURN [5, 6]
END FUNCTION

FUNCTION Start() AS VOID
    LET grid AS Grid
    grid.cells[1][2] = 7
    PRINT LEN(grid.cells), grid.cells[1][2]
    LET holder AS Holder = NEW Holder()
    PRINT LEN(Holder.shared), LEN(holder.own)
    LET pair AS INTEGER[0x2] = Make()
    LET same AS INTEGER[2] = pair
    PRINT Second(pair), Second(same)
    LET ten AS INTEGER[1_0]
    PRINT LEN(ten)
    LET n AS INTEGER = 2
    LET mixed AS INTEGER[n]
    PRINT LEN(mixed)
    LET region AS POINTER TO INTEGER[0x3] = NEW INTEGER[0x3]
    LET opaque AS POINTER TO VOID = region
    PRINT LEN(region), opaque IS POINTER TO INTEGER[0b11], opaque IS POINTER TO INTEGER[0x2]
    LET either AS INTEGER[0x2] OR STRING = pair
    PRINT either IS INTEGER[0b10], either IS INTEGER[2], either IS STRING
END FUNCTION
";

const OUTPUT: &str = "\
6 7
10 4
6 6
10
2
3 TRUE FALSE
TRUE TRUE FALSE
";

#[test]
fn vector_dimension_literals_take_every_integer_form() {
    support::assert_all_print("vector-dimension-literals", PROGRAM, OUTPUT);
}

#[test]
fn vector_dimension_literals_above_integer_are_refused() {
    // The last two: the largest that the toolchain can hold, and one that it
    // cannot.
    let lengths = [
        "2147483648",
        "0x80000000",
        "18446744073709551615",
        "999999999999999999999999999999999999999999",
    ];
    let forms = [
        "FUNCTION F(v AS INTEGER[@]) AS INTEGER\n    RETURN LEN(v)\nEND FUNCTION\n",
        "FUNCTION F(v AS POINTER TO INTEGER[@]) AS INTEGER\n    RETURN LEN(v)\nEND FUNCTION\n",
        "STRUCT S\n    v AS INTEGER[@]\nEND STRUCT\n",
        "FUNCTION F() AS VOID\n    LET v AS INTEGER[@]\nEND FUNCTION\n",
        "FUNCTION F(v AS POINTER TO VOID) AS BOOLEAN\n    RETURN v IS POINTER TO INTEGER[@]\nEND FUNCTION\n",
        "FUNCTION F(v AS INTEGER[2] OR NULL) AS BOOLEAN\n    RETURN v IS INTEGER[@]\nEND FUNCTION\n",
    ];
    let directory = support::TestDir::new("vector-dimension-overflow").expect("create directory");
    let source = directory.join("main.bn");
    let mut failures = Vec::new();
    for form in forms {
        for length in lengths {
            let program = form.replace('@', length);
            fs::write(
                &source,
                format!("{program}\nFUNCTION Start() AS VOID\nEND FUNCTION\n"),
            )
            .expect("write program");
            for mut command in [support::bni(), support::bnc()] {
                if command.get_program() == support::bni().get_program() {
                    command.arg("check").arg(&source);
                } else {
                    command.args(["--emit", "ir"]).arg(&source);
                }
                let mut output =
                    support::run(&mut command, None, Duration::from_secs(60)).expect("run");
                output.accept_expected_status();
                let stderr = String::from_utf8_lossy(&output.stderr);
                if output.status.code() != Some(1) || !stderr.contains("NUMERIC_OVERFLOW") {
                    failures.push(format!("{program}: {stderr}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The name of a type leaves out a length that only the run knows, as it is
/// written, `[]`.
#[test]
fn the_name_of_a_type_shows_no_length_that_only_the_run_knows() {
    let directory = support::TestDir::new("vector-type-name").expect("create directory");
    let cell = support::matrix::Cell {
        name: "names".to_owned(),
        source: "FUNCTION Show(p AS INTEGER[], r AS STRING[][3]) AS VOID
    PRINT TYPEOF(p), TYPEOF(r)
END FUNCTION

FUNCTION Start() AS VOID
    LET n AS INTEGER = 2
    LET v AS INTEGER[n] = [1, 2]
    LET w AS STRING[n][3]
    LET fixed AS STRING[2][3]
    PRINT TYPEOF(v), TYPEOF(w), TYPEOF(fixed)
    Show(v, fixed)
END FUNCTION
"
        .to_owned(),
        expected: "INT32[] STRING[][3] STRING[2][3]\nINT32[] STRING[][3]\n".to_owned(),
    };
    support::matrix::run_three_mode_matrix(&[cell], &directory, &[], &[], &[]);
}
