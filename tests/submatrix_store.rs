// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A store of a whole matrix into an element of a vector of three or more
//! dimensions copies its elements, on both backends.

#![allow(
    unreachable_pub,
    unused_macros,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

const TAG: &str = r#"CLASS Tag
    PUBLIC name AS STRING
    PUBLIC FUNCTION CONSTRUCTOR(name AS STRING)
        SELF.name = name
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "end " + SELF.name
    END FUNCTION
END CLASS
"#;

/// Runs `body` as `Start`, after `declarations`, and expects `lines`.
fn prints(declarations: &str, body: &str, lines: &[&str]) {
    let body = body.trim_matches('\n');
    let source = format!("{TAG}{declarations}\nFUNCTION Start() AS VOID\n{body}\nEND FUNCTION\n");
    support::dual_parity(&source, Some(&(lines.join("\n") + "\n")));
}

#[test]
fn a_stored_matrix_is_a_copy() {
    prints(
        "",
        r"
    LET v AS INTEGER[2][2][3]
    LET m AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]
    v[1] = m
    m[0][0] = 70
    v[1][1][2] = 60
    PRINT v[1][0][0], v[1][0][2], v[1][1][0], v[1][1][2]
    PRINT v[0][0][0], v[0][1][2]
    PRINT m[0][0], m[1][2]",
        &["1 3 4 60", "0 0", "70 6"],
    );
}

#[test]
fn a_matrix_moves_between_elements() {
    prints(
        "",
        r"
    LET v AS INTEGER[2][2][2] = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]]
    LET kept AS INTEGER[2][2] = v[0]
    v[0] = v[1]
    v[1] = kept
    v[1] = v[1]
    v[0][0][0] = 50
    PRINT v[0][0][0], v[0][0][1], v[0][1][0], v[0][1][1]
    PRINT v[1][0][0], v[1][0][1], v[1][1][0], v[1][1][1]
    v[0] = [[9, 9], [9, 0]]
    PRINT v[0][1][0], v[0][1][1], v[1][0][0]",
        &["50 6 7 8", "1 2 3 4", "9 0 1"],
    );
}

#[test]
fn a_deeper_element_takes_a_matrix() {
    prints(
        "",
        r"
    LET v AS INT64[2][2][2][2]
    LET m AS INT64[2][2] = [[1, 2], [3, 4]]
    v[1][0] = m
    v[0] = v[1]
    PRINT v[0][0][1][1], v[0][1][1][1], v[1][0][1][0], v[1][1][0][0]",
        &["4 0 3 0"],
    );
}

#[test]
fn a_matrix_of_text_and_booleans_is_stored() {
    prints(
        "",
        r#"
    LET v AS STRING[2][2][2]
    LET m AS STRING[2][2] = [["a", "b"], ["c", "d"]]
    v[0] = m
    m[1][1] = "z"
    PRINT v[0][1][1] + v[0][0][0] + v[1][1][1] + "."
    LET w AS BOOLEAN[2][2][2]
    w[1] = [[TRUE, FALSE], [FALSE, TRUE]]
    PRINT w[1][0][0], w[1][1][0], w[1][1][1], w[0][1][1]"#,
        &["da.", "TRUE FALSE TRUE FALSE"],
    );
}

#[test]
fn a_matrix_of_objects_ends_when_it_is_replaced() {
    prints(
        "",
        r#"
    LET v AS Tag[2][2][1] = [[[NEW Tag("a")], [NEW Tag("b")]], [[NEW Tag("c")], [NEW Tag("d")]]]
    LET m AS Tag[2][1] = [[NEW Tag("e")], [NEW Tag("f")]]
    v[1] = m
    PRINT "stored"
    v[1] = v[1]
    PRINT "same"
    v[0] = v[1]
    v[1] = [[NEW Tag("g")], [NEW Tag("h")]]
    PRINT v[0][1][0].name + v[1][1][0].name"#,
        &[
            "end c", "end d", "stored", "same", "end a", "end b", "fh", "end e", "end f", "end g",
            "end h",
        ],
    );
}

#[test]
fn a_matrix_of_structs_is_stored() {
    prints(
        "STRUCT Cell\n    n AS INTEGER = 3\n    tag AS Tag OR NULL = NULL\n    \
         row AS INTEGER[2] = [1, 2]\nEND STRUCT",
        r#"
    LET v AS Cell[2][2][2]
    LET m AS Cell[2][2]
    LET cell AS Cell
    LET empty AS Cell
    cell.n = 8
    cell.tag = NEW Tag("t")
    m[1][0] = cell
    cell.tag = NULL
    m[1][1].row[1] = 20
    v[1] = m
    m[1][0] = empty
    m[1][1].row[1] = 0
    PRINT v[1][1][0].n, v[1][1][1].row[1], v[0][1][0].n, v[0][1][1].row[1]
    v[0] = v[1]
    v[1][1][0] = empty
    PRINT "held"
    v[0][1][0] = v[0][0][0]
    PRINT "last""#,
        &["8 20 3 2", "held", "end t", "last"],
    );
}

#[test]
fn a_field_and_a_static_take_a_matrix() {
    prints(
        "STRUCT Box\n    cells AS INTEGER[2][2][2]\nEND STRUCT\nCLASS Holder\n    \
         PUBLIC cells AS INTEGER[2][2][2]\n    PUBLIC STATIC shared AS INTEGER[2][2][2]\n    \
         PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    \
         PUBLIC FUNCTION Put(m AS INTEGER[2][2]) AS VOID\n        SELF.cells[0] = m\n    \
         END FUNCTION\nEND CLASS",
        r"
    LET m AS INTEGER[2][2] = [[1, 2], [3, 4]]
    LET box AS Box
    box.cells[1] = m
    LET holder AS Holder = NEW Holder()
    holder.cells[1] = box.cells[1]
    holder.Put(m)
    Holder.shared[1] = m
    m[0][0] = 0
    PRINT box.cells[1][0][0], box.cells[1][1][1], box.cells[0][1][1]
    PRINT holder.cells[1][0][0], holder.cells[0][1][0]
    PRINT Holder.shared[1][0][0], Holder.shared[1][1][1], Holder.shared[0][1][1]",
        &["1 4 0", "1 3", "1 4 0"],
    );
}

#[test]
fn a_matrix_of_no_elements_is_stored() {
    prints(
        "",
        r"
    LET v AS INTEGER[2][0][3]
    LET m AS INTEGER[0][3]
    v[1] = m
    LET w AS INTEGER[2][2][0]
    LET n AS INTEGER[2][0]
    w[0] = n
    PRINT LEN(v), LEN(w[0])",
        &["0 0"],
    );
}
