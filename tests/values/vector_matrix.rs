// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Vector conformance matrix (0.7.md, "Vectors"): operations crossed with
//! places and elements, and operations crossed with literal, computed and open
//! dimensions, ranks and lengths. Each cell is one BN program run on `bni`,
//! static `bnc` and `bnc --dynamic-libraries`; the expected text comes from
//! the rules, never from one backend. Session-turn cells run through `bnr`,
//! the only session surface. Known failures are a ratchet: a listed cell must
//! still fail for its listed reason, an unlisted one must pass.

use super::support;

use std::time::Duration;

#[cfg(unix)]
use support::matrix::{
    leak_failures, run_cell_on_three_modes, sanitizer_failures, sanitizing_clang,
};
use support::{
    TestDir, bnr,
    matrix::{Cell, KnownFailures, run_three_mode_matrix, selected},
    run,
};

/// Cells a mode does not run as the rules define, each with what it
/// does instead. A ratchet: remove a cell when it passes; never add one to make a
/// test green.
const KNOWN_BNI_FAILURES: KnownFailures = &[];
const KNOWN_BNC_FAILURES: KnownFailures = &[
    ("store-element / alternative", "TARGET_UNSUPPORTED_TYPE"),
    ("store-row / alternative", "TARGET_UNSUPPORTED_TYPE"),
];
const KNOWN_BNC_DYNAMIC_FAILURES: KnownFailures = &[
    ("store-element / alternative", "TARGET_UNSUPPORTED_TYPE"),
    ("store-row / alternative", "TARGET_UNSUPPORTED_TYPE"),
];

const KNOWN_ELEMENT_FAILURES: KnownFailures = &[
    ("element INT16 / alternative", "TYPE_MISMATCH"),
    ("element Point / alternative", "TYPE_MISMATCH"),
];

/// Known `LeakSanitizer` failures of the matrix: the class frees no such field.
const KNOWN_LEAK_FAILURES: KnownFailures = &[
    ("element Point / field class", "LeakSanitizer"),
    ("element Bag / field class", "LeakSanitizer"),
];

const STORE_THROUGH_ALTERNATIVE: &str =
    "bnc stores no element or row through a narrowed alternative";
const DESTRUCTURED_NAMES: &str = "a session keeps no name of a destructuring LET";
const LITERAL_IN_ALTERNATIVE: &str =
    "a literal takes its type from its elements in an alternative destination";
const STRUCT_VECTOR_FIELD: &str =
    "bnc does not free a class field that is a vector of STRUCT values";
const COMPUTED_LENGTH_IN_SESSION: &str = "a session does not keep the computed length of a vector";

/// Why each known failure of the matrix is there (a cell is one known failure
/// when any mode lists it). The test below refuses a ratchet entry without a
/// reason and a reason without its entry.
const KNOWN_REASONS: &[(&str, &str)] = &[
    ("store-element / alternative", STORE_THROUGH_ALTERNATIVE),
    ("store-row / alternative", STORE_THROUGH_ALTERNATIVE),
    ("destructure / session", DESTRUCTURED_NAMES),
    ("element INT16 / alternative", LITERAL_IN_ALTERNATIVE),
    ("element Point / alternative", LITERAL_IN_ALTERNATIVE),
    ("element Point / field class", STRUCT_VECTOR_FIELD),
    ("element Bag / field class", STRUCT_VECTOR_FIELD),
    ("computed declare / session", COMPUTED_LENGTH_IN_SESSION),
    ("computed default / session", COMPUTED_LENGTH_IN_SESSION),
    ("computed assign / session", COMPUTED_LENGTH_IN_SESSION),
    (
        "computed two dimensions / session",
        COMPUTED_LENGTH_IN_SESSION,
    ),
    (
        "computed n changes after LET / session",
        COMPUTED_LENGTH_IN_SESSION,
    ),
    ("computed alternative / session", COMPUTED_LENGTH_IN_SESSION),
];

/// Session cells: `bnr` input lines and the exact standard output.
const SESSION_CELLS: &[(&str, &str, &str)] = &[
    (
        "declare / session",
        "LET v AS INTEGER[2] = [1, 2]\nPRINT v\n",
        "[1, 2]\n",
    ),
    (
        "default / session",
        "LET v AS INTEGER[2]\nPRINT v\n",
        "[0, 0]\n",
    ),
    (
        "assign / session",
        "LET v AS INTEGER[2] = [1, 2]\nLET w AS INTEGER[2] = [3, 4]\nv = w\nPRINT v\n",
        "[3, 4]\n",
    ),
    (
        "assign-self / session",
        "LET v AS INTEGER[2] = [1, 2]\nv = v\nPRINT v\n",
        "[1, 2]\n",
    ),
    (
        "store-element / session",
        "LET v AS INTEGER[2] = [1, 2]\nv[0] = 9\nPRINT v\n",
        "[9, 2]\n",
    ),
    (
        "store-row / session",
        "LET g AS INTEGER[2][2] = [[1, 2], [3, 4]]\ng[0] = [9, 10]\nPRINT g\n",
        "[[9, 10], [3, 4]]\n",
    ),
    (
        "literal / session",
        "LET v AS INTEGER[2] = [5, 6]\nPRINT v\n",
        "[5, 6]\n",
    ),
    (
        "literal-rows / session",
        "LET g AS INTEGER[2][2] = [[1, 2], [3, 4]]\nPRINT g\n",
        "[[1, 2], [3, 4]]\n",
    ),
    (
        "pass / session",
        "FUNCTION Sum(v AS INTEGER[]) AS INTEGER\n    RETURN v[0] + v[1]\nEND FUNCTION\nLET v AS INTEGER[2] = [1, 2]\nPRINT Sum(v)\n",
        "3\n",
    ),
    (
        "return / session",
        "FUNCTION Make() AS INTEGER[2]\n    LET v AS INTEGER[2] = [5, 6]\n    RETURN v\nEND FUNCTION\nLET v AS INTEGER[2] = Make()\nPRINT v\n",
        "[5, 6]\n",
    ),
    (
        "compare / session",
        "LET a AS INTEGER[2] = [1, 2]\nLET b AS INTEGER[2] = [1, 2]\nLET c AS INTEGER[2] = [3, 4]\nPRINT a = b, a = c\n",
        "TRUE FALSE\n",
    ),
    (
        "is / session",
        "LET m AS INTEGER[2] OR NULL = [1, 2]\nPRINT m IS INTEGER[2]\nPRINT m IS INTEGER[]\nIF m IS INTEGER[2] THEN\n    PRINT m[0]\nEND IF\n",
        "TRUE\nTRUE\n1\n",
    ),
    (
        "for-each / session",
        "LET v AS INTEGER[2] = [1, 2]\nLET s AS INTEGER = 0\nFOR EACH x IN v\n    s = s + x\nEND FOR\nPRINT s\n",
        "3\n",
    ),
    (
        "destructure / session",
        "LET v AS INTEGER[2] = [1, 2]\nLET [a, b] = v\nPRINT a, b\n",
        "1 2\n",
    ),
    (
        "len / session",
        "LET v AS INTEGER[2] = [1, 2]\nPRINT LEN(v)\n",
        "2\n",
    ),
    (
        "print / session",
        "LET v AS INTEGER[2] = [7, 8]\nPRINT v\n",
        "[7, 8]\n",
    ),
    (
        "release / session",
        "LET v AS INTEGER[2] = [1, 2]\nRELEASE v\nPRINT \"ok\"\n",
        "ok\n",
    ),
    (
        "computed declare / session",
        "LET n AS INTEGER = 2\nLET v AS INTEGER[n] = [1, 2]\nPRINT v\nPRINT LEN(v)\n",
        "[1, 2]\n2\n",
    ),
    (
        "computed default / session",
        "LET n AS INTEGER = 3\nLET v AS INTEGER[n]\nPRINT v\n",
        "[0, 0, 0]\n",
    ),
    (
        "computed assign / session",
        "LET n AS INTEGER = 2\nLET v AS INTEGER[n] = [1, 2]\nLET w AS INTEGER[n] = [3, 4]\nv = w\nPRINT v\n",
        "[3, 4]\n",
    ),
    (
        "computed two dimensions / session",
        "LET n AS INTEGER = 2\nLET g AS INTEGER[n][2] = [[1, 2], [3, 4]]\nPRINT LEN(g)\nPRINT g[1][0]\n",
        "4\n3\n",
    ),
    (
        "computed n changes after LET / session",
        "LET n AS INTEGER = 2\nLET v AS INTEGER[n] = [1, 2]\nn = 3\nPRINT LEN(v)\n",
        "2\n",
    ),
    (
        "computed alternative / session",
        "LET n AS INTEGER = 2\nLET m AS INTEGER[n] OR NULL = [1, 2]\nIF m IS INTEGER[] THEN\n    PRINT LEN(m)\nEND IF\nPRINT m IS NULL\n",
        "2\nFALSE\n",
    ),
];

const KNOWN_SESSION_FAILURES: KnownFailures = &[
    ("destructure / session", "NAME_NOT_FOUND"),
    ("computed declare / session", "INVALID_VECTOR_TYPE"),
    ("computed default / session", "INVALID_VECTOR_TYPE"),
    ("computed assign / session", "INVALID_VECTOR_TYPE"),
    ("computed two dimensions / session", "INVALID_VECTOR_TYPE"),
    (
        "computed n changes after LET / session",
        "INVALID_VECTOR_TYPE",
    ),
    ("computed alternative / session", "INVALID_VECTOR_TYPE"),
];

#[test]
fn every_known_failure_states_its_reason() {
    let known = [
        KNOWN_BNI_FAILURES,
        KNOWN_BNC_FAILURES,
        KNOWN_BNC_DYNAMIC_FAILURES,
        KNOWN_ELEMENT_FAILURES,
        KNOWN_SESSION_FAILURES,
        KNOWN_LEAK_FAILURES,
    ];
    let mut cells = std::collections::BTreeSet::new();
    for list in known {
        for (cell, _) in list {
            cells.insert(*cell);
        }
    }
    let reasons: std::collections::BTreeSet<&str> =
        KNOWN_REASONS.iter().map(|(cell, _)| *cell).collect();
    assert_eq!(cells, reasons, "every ratchet entry has one reason");
}

fn session_cells() -> Vec<Cell> {
    SESSION_CELLS
        .iter()
        .map(|(name, input, expected)| Cell {
            name: (*name).to_owned(),
            source: (*input).to_owned(),
            expected: (*expected).to_owned(),
        })
        .collect()
}

fn session_outcome(output: &support::ProcessOutput, expected: &str) -> Result<(), String> {
    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    if output.status.success() && stdout == expected {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let code = stderr
        .lines()
        .find_map(|line| line.split_once("error[").map(|(_, code)| code))
        .and_then(|code| code.split_once(']'))
        .map(|(code, _)| code.to_owned());
    Err(code.unwrap_or_else(|| "WRONG".to_owned()))
}

#[test]
fn operations_in_every_place_match_the_rules_on_three_modes() {
    let directory = TestDir::new("vector-operations").expect("create test directory");
    let cells = selected(support::vector_cells::operation_cells(), "BN_VECTOR_CELL");
    run_three_mode_matrix(
        &cells,
        &directory,
        KNOWN_BNI_FAILURES,
        KNOWN_BNC_FAILURES,
        KNOWN_BNC_DYNAMIC_FAILURES,
    );
}

#[test]
fn elements_in_every_place_match_the_rules_on_three_modes() {
    let directory = TestDir::new("vector-elements").expect("create test directory");
    let cells = selected(support::vector_cells::element_cells(), "BN_VECTOR_CELL");
    run_three_mode_matrix(
        &cells,
        &directory,
        KNOWN_ELEMENT_FAILURES,
        KNOWN_ELEMENT_FAILURES,
        KNOWN_ELEMENT_FAILURES,
    );
}

#[test]
fn dimensions_ranks_and_lengths_are_covered_for_every_operation() {
    let directory = TestDir::new("vector-dimensions").expect("create test directory");
    let cells = selected(support::vector_cells::dimension_cells(), "BN_VECTOR_CELL");
    assert!(cells.len() >= 40, "the cover has {} cells", cells.len());
    run_three_mode_matrix(&cells, &directory, &[], &[], &[]);
}

#[test]
fn session_turn_cells_match_the_rules_in_bnr() {
    let cells = session_cells();
    let timeout = Duration::from_secs(60);
    let mut report = Vec::new();
    let mut failing = Vec::new();
    for cell in &cells {
        let mut command = bnr();
        let output = run(&mut command, Some(cell.source.as_bytes()), timeout).expect("run bnr");
        let result = session_outcome(&output, &cell.expected);
        if let Err(reason) = &result {
            failing.push(format!("    (\"{}\", \"{reason}\"),", cell.name));
        }
        let listed = KNOWN_SESSION_FAILURES
            .iter()
            .find(|(known, _)| *known == cell.name);
        match (result, listed) {
            (Ok(()), Some(_)) => report.push(format!(
                "`{}` now passes: remove it from the known-failure list",
                cell.name
            )),
            (Err(reason), None) => report.push(format!("`{}` fails: {reason}", cell.name)),
            (Err(reason), Some((_, listed_reason))) if reason != *listed_reason => {
                report.push(format!(
                    "`{}` fails differently: {reason}, listed {listed_reason}",
                    cell.name
                ));
            }
            _ => {}
        }
    }
    assert!(
        report.is_empty(),
        "{}\n\nfailing cells:\n{}",
        report.join("\n"),
        failing.join("\n")
    );
}

/// The matrix compares each cell with the rule, not with backend output: a
/// model that says a copied vector shares its source's later change must fail
/// in every compiled mode, and the correct model passes.
#[cfg(unix)]
#[test]
fn a_planted_wrong_copy_is_reported_on_every_mode() {
    let source = "FUNCTION Start() AS VOID\n    LET a AS INTEGER[2] = [1, 2]\n    LET b AS INTEGER[2] = a\n    a[0] = 9\n    PRINT b\nEND FUNCTION\n";
    let directory = TestDir::new("vector-planted-copy").expect("create test directory");
    let correct = Cell {
        name: "planted copy".to_owned(),
        source: source.to_owned(),
        expected: "[1, 2]\n".to_owned(),
    };
    let wrong = Cell {
        expected: "[9, 2]\n".to_owned(),
        ..correct.clone()
    };
    for outcome in run_cell_on_three_modes(&correct, &directory, 0) {
        assert!(outcome.is_ok(), "the correct model passes: {outcome:?}");
    }
    for outcome in run_cell_on_three_modes(&wrong, &directory, 1) {
        assert!(outcome.is_err(), "a wrong copy is reported: {outcome:?}");
    }
}

/// AddressSanitizer finds no use after release, double free or out-of-bounds
/// read in the matrix on `bnc`; leak detection is on for cells that keep
/// nothing in a `STATIC`.
#[cfg(unix)]
#[test]
fn address_sanitizer_finds_no_fault_in_the_matrix() {
    let mut cells = selected(support::vector_cells::operation_cells(), "BN_VECTOR_CELL");
    cells.extend(selected(
        support::vector_cells::element_cells(),
        "BN_VECTOR_CELL",
    ));
    let (no_statics, statics): (Vec<Cell>, Vec<Cell>) = cells
        .into_iter()
        .filter(|cell| {
            !matches!(
                cell.name.as_str(),
                "store-element / alternative"
                    | "store-row / alternative"
                    | "element INT16 / alternative"
                    | "element Point / alternative"
            )
        })
        .partition(|cell| !cell.source.contains("STATIC"));
    let failures = sanitizer_failures(&statics, "vector-asan");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let failures = leak_failures(&no_statics, "vector-leaks");
    let mut unexpected = Vec::new();
    for line in &failures {
        if !KNOWN_LEAK_FAILURES
            .iter()
            .any(|(name, _)| line.starts_with(name))
        {
            unexpected.push(line.clone());
        }
    }
    assert!(unexpected.is_empty(), "{}", unexpected.join("\n"));
    for (name, _) in KNOWN_LEAK_FAILURES {
        assert!(
            failures.iter().any(|line| line.starts_with(name)),
            "`{name}` now passes: remove it from the known-leak list"
        );
    }
}

/// The dimension cells hold the vectors that `bnc` keeps on the heap (computed
/// and open dimensions): none reads released memory or leaks.
#[cfg(unix)]
#[test]
fn address_sanitizer_finds_no_fault_in_the_dimension_cells() {
    let cells = selected(support::vector_cells::dimension_cells(), "BN_VECTOR_CELL");
    let failures = leak_failures(&cells, "vector-dimension-leaks");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A function of generated LLVM that reads a buffer after its release, with no
/// call that `AddressSanitizer` intercepts at the read.
#[cfg(unix)]
const READ_OF_A_RELEASED_BUFFER: &str = "declare ptr @malloc(i64)
declare void @free(ptr)

define i32 @main() {
  %buffer = call ptr @malloc(i64 8)
  store volatile i32 7, ptr %buffer
  call void @free(ptr %buffer)
  %read = load volatile i32, ptr %buffer
  %status = sub i32 %read, %read
  ret i32 %status
}
";

/// The sanitized runs of the matrices see the loads and stores of the generated
/// code, not only the calls to the C library: LLVM instruments a function only
/// when it carries `sanitize_address`, which `bnc` does not emit.
#[cfg(unix)]
#[test]
fn the_sanitizer_reports_a_generated_read_of_a_released_buffer() {
    let directory = TestDir::new("vector-planted-read").expect("create test directory");
    let module = directory.join("module.ll");
    std::fs::write(&module, READ_OF_A_RELEASED_BUFFER).expect("write the module");
    let program = directory.join("planted");
    let timeout = Duration::from_secs(60);
    let built = run(
        std::process::Command::new(sanitizing_clang(&directory))
            .arg("-O2")
            .arg(&module)
            .arg("-o")
            .arg(&program),
        None,
        timeout,
    )
    .expect("run clang");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut ran = run(&mut std::process::Command::new(&program), None, timeout)
        .expect("run the planted program");
    ran.accept_expected_status();
    let report = String::from_utf8_lossy(&ran.stderr);
    assert!(!ran.status.success(), "the planted read is silent");
    assert!(
        report.contains("AddressSanitizer: heap-use-after-free"),
        "the planted read is named: {report}"
    );
}
