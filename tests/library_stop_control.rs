// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![allow(
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/library_stops.rs"]
mod library_stops;
#[path = "support/mod.rs"]
mod support;

use library_stops::{Library, Stop};

#[test]
fn control_characters_in_source_comments_preserve_a_library_stop_report() {
    // The lexer ends a line comment at LF or CR. All other Unicode control
    // characters can occur in its text.
    let controls: String = (0..=0x9f)
        .filter_map(char::from_u32)
        .filter(|character| character.is_control() && !matches!(character, '\n' | '\r'))
        .collect();
    Library(
        "EXPORT FUNCTION Divide(divisor AS INTEGER) AS INTEGER\n    RETURN 1 DIV divisor\nEND FUNCTION\n",
    )
    .assert_stop(
        "library-stop-source-controls",
        &format!(
            "IMPORT BNProbe AS Probe\nFUNCTION Start() AS VOID\n    PRINT \"before\"\n    PRINT Probe.Divide(0) // before{controls}after\nEND FUNCTION\n"
        ),
        &Stop {
            diagnostic: "DIVISION_BY_ZERO",
            place: "main.bn:4:",
            label: "^ zero divisor",
        },
    );
}
