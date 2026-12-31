// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `LEN` of a vector is the product of its dimensions (0.7.md, "Vectors"),
//! whether each is a literal, an expression or the open one of a parameter;
//! an index still goes by rows.

use super::support::{assert_all_print, assert_all_stop, bni, run};
use std::time::Duration;

#[test]
fn the_length_of_a_vector_is_the_product_of_its_dimensions() {
    assert_all_print(
        "vector-length",
        "STRUCT Pair\n    a AS INTEGER = 1\nEND STRUCT\n\n\
         FUNCTION Open(v AS INTEGER[][3]) AS INTEGER\n    RETURN LEN(v)\nEND FUNCTION\n\n\
         FUNCTION Last(v AS INTEGER[][3]) AS INTEGER\n    \
         RETURN v[LEN(v) - LEN(v[0]) - 2][2]\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\n    LET n AS INTEGER = 2\n    LET zero AS INTEGER = 0\n    \
         LET pairs AS Pair[n][3]\n    LET cube AS INTEGER[2][3][4]\n    LET fixed AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]\n    \
         LET none AS Pair[zero][3]\n    LET line AS INTEGER[n]\n    \
         PRINT LEN(pairs), LEN(pairs[1]), pairs[1][2].a\n    \
         PRINT LEN(cube), LEN(cube[1]), LEN(cube[1][2])\n    \
         PRINT LEN(fixed), Open(fixed), Last(fixed)\n    PRINT LEN(none), LEN(line)\nEND FUNCTION\n",
        "6 3 1\n24 12 4\n6 6 6\n0 2\n",
    );
}

#[test]
fn an_index_is_bounded_by_the_rows_not_by_the_length() {
    assert_all_stop(
        "row-bound",
        "FUNCTION Row(v AS INTEGER[][3], i AS INTEGER) AS INTEGER\n    RETURN v[i][0]\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\n    LET v AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]\n    \
         PRINT Row(v, 1)\n    PRINT Row(v, 2)\nEND FUNCTION\n",
        "4\n",
        "INDEX_OUT_OF_BOUNDS",
    );
}

/// Dimensions known only at run time after the first one: `bnc` refuses the
/// type, so only `bni` runs it.
#[test]
fn the_length_counts_inner_dimensions_known_at_run_time() {
    let directory = super::support::TestDir::new("inner-dimension").expect("a directory");
    let source = directory.join("main.bn");
    std::fs::write(
        &source,
        "FUNCTION Start() AS VOID\n    LET n AS INTEGER = 2\n    LET m AS INTEGER = 3\n    \
         LET v AS INTEGER[n][m]\n    LET w AS INTEGER[n][3][m]\n    \
         PRINT LEN(v), LEN(v[0]), LEN(w), LEN(w[1])\nEND FUNCTION\n",
    )
    .expect("the program");
    let output = run(bni().arg("run").arg(&source), None, Duration::from_secs(60)).expect("bni");
    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    assert_eq!(stdout, "6 3 18 9\n");
}
