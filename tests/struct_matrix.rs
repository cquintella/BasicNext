// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A fixed vector of two or more dimensions as a field of a `STRUCT` or a
//! `CLASS`, or a `STATIC` (language/0.7/0.7.md, "Vectors"): the same output on
//! `bni` and `bnc`, and no object alive at the end.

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
STRUCT Tags
    cells AS Tag[1][2] = [[NEW Tag("first"), NEW Tag("second")]]
END STRUCT
"#;

const GRID: &str = "STRUCT Grid
    first AS INTEGER
    cells AS INTEGER[2][3]
    last AS INTEGER
END STRUCT
";

const TEXT: &str = "FUNCTION Text(number AS INTEGER) AS STRING
    RETURN \"w\" + number AS STRING
END FUNCTION
";

const WORDS: &str = "STRUCT Words
    cells AS STRING[2][2]
END STRUCT
FUNCTION Text(number AS INTEGER) AS STRING
    RETURN \"w\" + number AS STRING
END FUNCTION
FUNCTION Filled(start AS INTEGER) AS Words
    LET words AS Words
    FOR row AS INTEGER = 0 TO 1
        FOR column AS INTEGER = 0 TO 1
            words.cells[row][column] = Text(start + row * 2 + column)
        END FOR
    END FOR
    RETURN words
END FUNCTION
";

const PAGE: &str = "STRUCT Page
    words AS Words
    number AS INTEGER
END STRUCT
";

const CUBE: &str = "STRUCT Cube
    cells AS STRING[2][2][2]
END STRUCT
";

const BOARD: &str = "CLASS Board
    PUBLIC STATIC shared AS INTEGER[2][2]
    PUBLIC cells AS STRING[2][2]
    PUBLIC words AS Words
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS
";

fn prints(declarations: &[&str], body: &str, expected: &str) {
    let declarations = declarations.concat();
    let source = format!("{declarations}\nFUNCTION Start() AS VOID\n{body}\nEND FUNCTION\n");
    support::dual_parity(&source, Some(expected));
}

#[test]
fn an_element_of_a_matrix_field_is_stored_in_place() {
    prints(
        &[GRID],
        "    LET grid AS Grid
    grid.first = 1
    grid.last = 2
    grid.cells[1][2] = 7
    grid.cells[0][0] = 5
    PRINT grid.first, grid.last, LEN(grid.cells)
    FOR EACH cell IN grid.cells
        PRINT cell
    END FOR",
        "1 2 6\n5\n0\n0\n0\n0\n7\n",
    );
}

#[test]
fn a_row_of_a_matrix_field_is_stored_and_read_as_a_vector() {
    prints(
        &[GRID],
        "    LET grid AS Grid
    LET row AS INTEGER[3] = [4, 5, 6]
    grid.cells[1] = row
    row[0] = 0
    LET back AS INTEGER[3] = grid.cells[1]
    PRINT back[0], back[2], grid.cells[0][0], grid.first, grid.last",
        "4 6 0 0 0\n",
    );
}

#[test]
fn a_copy_of_a_struct_with_a_matrix_shares_no_element() {
    prints(
        &[WORDS],
        "    LET one AS Words = Filled(0)
    LET two AS Words = one
    two.cells[1][1] = Text(9)
    one.cells[0][0] = Text(8)
    PRINT one.cells[0][0], one.cells[1][1], two.cells[0][0], two.cells[1][1]
    one = two
    two.cells[0][1] = Text(7)
    PRINT one.cells[0][0], one.cells[0][1], one.cells[1][1]
    one = one
    PRINT one.cells[1][1]",
        "w8 w3 w0 w9\nw0 w1 w9\nw9\n",
    );
}

#[test]
fn a_whole_matrix_replaces_a_field() {
    prints(
        &[WORDS],
        "    LET words AS Words = Filled(0)
    LET other AS STRING[2][2] = [[Text(10), Text(11)], [Text(12), Text(13)]]
    words.cells = other
    other[1][0] = Text(1)
    PRINT words.cells[1][0], other[1][0]",
        "w12 w1\n",
    );
}

#[test]
fn a_struct_with_a_matrix_travels_inside_other_values() {
    prints(
        &[WORDS, PAGE],
        "    LET page AS Page
    page.words = Filled(0)
    page.words.cells[0][1] = Text(5)
    LET copy AS Page = page
    page.words.cells[0][1] = Text(6)
    LET pages AS Page[2]
    copy.number = 1
    pages[1] = copy
    LET all AS Page[2] = pages
    pages[1].words.cells[1][0] = Text(4)
    PRINT copy.words.cells[0][1], all[1].words.cells[0][1], all[1].words.cells[1][0], pages[1].words.cells[1][0], all[1].number",
        "w5 w5 w2 w4 1\n",
    );
}

#[test]
fn three_dimensions_are_copied_whole() {
    prints(
        &[TEXT, CUBE],
        "    LET cube AS Cube
    cube.cells[1][0][1] = Text(3)
    LET copy AS Cube = cube
    cube.cells[1][0][1] = Text(4)
    PRINT copy.cells[1][0][1], cube.cells[1][0][1], LEN(copy.cells)",
        "w3 w4 8\n",
    );
}

#[test]
fn the_objects_of_a_matrix_field_end_once_with_the_last_struct() {
    prints(
        &[TAG],
        r#"    LET one AS Tags
    IF TRUE THEN
        LET two AS Tags = one
        two.cells[0][1] = NEW Tag("third")
        PRINT two.cells[0][1].name, one.cells[0][1].name
    END IF
    one.cells[0][0] = NEW Tag("fourth")
    PRINT "last""#,
        "third second\nend third\nend first\nlast\nend fourth\nend second\n",
    );
}

#[test]
fn a_matrix_in_an_object_and_in_a_static_is_stored_in_place() {
    prints(
        &[WORDS, BOARD],
        "    LET board AS Board = NEW Board()
    board.cells[1][0] = Text(1)
    board.words.cells[0][1] = Text(2)
    Board.shared[1][0] = 5
    Board.shared[1][1] = Board.shared[1][0] + 1
    PRINT board.cells[1][0], board.words.cells[0][1], Board.shared[1][0], Board.shared[1][1], Board.shared[0][0]",
        "w1 w2 5 6 0\n",
    );
}

#[test]
fn structs_with_a_matrix_are_compared_by_element() {
    prints(
        &[WORDS],
        "    LET one AS Words = Filled(0)
    LET two AS Words = Filled(0)
    PRINT one = two
    two.cells[1][1] = Text(9)
    PRINT one = two",
        "TRUE\nFALSE\n",
    );
}

#[test]
fn an_index_outside_a_matrix_field_stops_the_program_on_both_backends() {
    for place in ["2][0", "0][3", "-1][0"] {
        let source = format!(
            "{GRID}FUNCTION Start() AS VOID\n    LET grid AS Grid\n    grid.cells[{place}] = 1\nEND FUNCTION\n"
        );
        let folder = support::TestDir::new("struct-matrix").expect("a folder");
        let program = folder.join("program.bn");
        std::fs::write(&program, source).expect("write the program");
        let native = support::compile_native(&program, &folder);
        for output in [
            support::bni().arg("run").arg(&program).output(),
            std::process::Command::new(native).output(),
        ] {
            let output = output.expect("run the program");
            let errors = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "[{place}]: {output:?}");
            assert!(
                errors.contains("INDEX_OUT_OF_BOUNDS"),
                "[{place}]: {errors}"
            );
        }
    }
}

#[test]
fn a_struct_with_objects_that_the_program_never_makes_is_compiled() {
    for (field, value) in [
        ("Tag[2]", "[NEW Tag(), NEW Tag()]"),
        ("Tag[1][2]", "[[NEW Tag(), NEW Tag()]]"),
    ] {
        let source = format!(
            "CLASS Tag\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\nSTRUCT Tags\n    cells AS {field} = {value}\nEND STRUCT\nFUNCTION Start() AS VOID\n    PRINT \"ok\"\nEND FUNCTION\n"
        );
        let folder = support::TestDir::new("struct-matrix").expect("a folder");
        let program = folder.join("program.bn");
        std::fs::write(&program, source).expect("write the program");
        let native = support::compile_native(&program, &folder);
        let output = std::process::Command::new(native)
            .output()
            .expect("run the program");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "ok\n", "{field}");
    }
}
