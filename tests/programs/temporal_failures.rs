// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A temporal text or value that is not valid (temporal.md): the same
//! diagnostic, with its facts, in every mode, whatever the bytes of the text.

use super::parity_regressions::run_inline_arc_parity;

/// In the three modes, `statement` ends the program with `error[line`.
fn fails(statement: &str, line: &str) {
    let source = format!(
        "FUNCTION Start() AS VOID\n    PRINT \"before\"\n    {statement}\n    PRINT \"never\"\nEND FUNCTION\n"
    );
    for (mode, output) in run_inline_arc_parity("temporal-failure", &source) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("error[{line}\n")),
            "{mode}: {statement}\n{stderr}"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "before\n",
            "{mode}: {statement}"
        );
        assert_eq!(output.status.code(), Some(1), "{mode}: {statement}");
    }
}

#[test]
fn a_text_that_is_not_a_date_or_a_time() {
    fails(
        "PRINT Date.Parse(\"2026-13-45\")",
        "INVALID_DATE]: Invalid date: 2026-13-45 is not a valid DATE",
    );
    fails(
        "PRINT Time.Parse(\"noon\")",
        "INVALID_TIME]: Invalid time: TIME must be HH:MM:SS.mmm",
    );
}

/// A character of several bytes where a digit is expected is a wrong text,
/// not a position inside a character.
#[test]
fn a_text_with_a_character_of_several_bytes() {
    fails(
        "PRINT Time.Parse(\"12:34:€\")",
        "INVALID_TIME]: Invalid time: TIME must be HH:MM:SS.mmm",
    );
    fails(
        "PRINT Timestamp.Parse(\"2026-01-01T12:34:€Z\")",
        "PARSE_ERROR]: Runtime value could not be parsed: \
         '2026-01-01T12:34:€Z' is not an RFC 3339 TIMESTAMP",
    );
}

/// A zone the database does not know fails where its rules are needed.
#[test]
fn a_zone_that_is_not_known() {
    for operation in [
        "TimeZone.Offset(TimeZone.Parse(\"Not/AZone\"), Timestamp.Parse(\"2026-01-01T00:00:00Z\"))",
        "TimeZone.IsDST(TimeZone.Parse(\"Not/AZone\"), Timestamp.Parse(\"2026-01-01T00:00:00Z\"))",
        "Timestamp.AtZone(Timestamp.Parse(\"2026-01-01T00:00:00Z\"), TimeZone.Parse(\"Not/AZone\"))",
    ] {
        let source = format!("FUNCTION Start() AS VOID\n    PRINT {operation}\nEND FUNCTION\n");
        let mut first = None;
        for (mode, output) in run_inline_arc_parity("unknown-zone", &source) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let line = stderr.lines().next().unwrap_or_default().to_owned();
            assert!(
                line.starts_with("error[INVALID_TIMEZONE]: ") && line.contains("Not/AZone"),
                "{mode}: {operation}\n{stderr}"
            );
            assert_eq!(output.status.code(), Some(1), "{mode}: {operation}");
            assert_eq!(*first.get_or_insert_with(|| line.clone()), line, "{mode}");
        }
    }
}
