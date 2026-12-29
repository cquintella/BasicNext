// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bnc` and the length of a fixed vector, one number of the source: neither
//! the text it gives LLVM nor the time LLVM takes grows with it.

#![allow(
    unreachable_pub,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    clippy::allow_attributes_without_reason,
    reason = "integration test"
)]

#[path = "support/mod.rs"]
mod support;

const PAIR: &str = "STRUCT Pair
    a AS INTEGER = 1
    b AS INTEGER = 2
END STRUCT
";

/// The `STRUCT` that `ty` needs.
fn declared(ty: &str) -> &str {
    if ty.starts_with("Pair") { PAIR } else { "" }
}

/// A program whose local `v` has the type `ty`; its body then runs `body`.
fn local(ty: &str, body: &str) -> String {
    let pair = declared(ty);
    format!("{pair}FUNCTION Start() AS VOID\n    LET v AS {ty}\n    {body}\nEND FUNCTION\n")
}

/// As [`local`], for the `STATIC` field `Hold.v`.
fn shared(ty: &str, body: &str) -> String {
    let pair = declared(ty);
    format!(
        "{pair}CLASS Hold\n    PUBLIC STATIC v AS {ty}\nEND CLASS\nFUNCTION Start() AS VOID\n    {body}\nEND FUNCTION\n"
    )
}

/// The text `bnc` gives LLVM for `source`.
fn llvm(source: &str) -> String {
    let folder = support::TestDir::new("large-vectors").expect("a folder");
    let program = folder.join("program.bn");
    std::fs::write(&program, source).expect("write the program");
    let product = folder.join("program.ll");
    let built = support::bnc()
        .args(["--emit", "llvm", "-o"])
        .args([&product, &program])
        .output()
        .expect("run bnc");
    assert!(built.status.success(), "{built:?}\n{source}");
    std::fs::read_to_string(product).expect("the LLVM text")
}

/// LLVM takes minutes over one store or load of an array of many elements, so
/// none may appear; the program then compiles and prints what `bni` prints.
fn zeroed_at_once(source: &str, length: &str, expected: &str) {
    let text = llvm(source);
    let array = format!("[{length} x ");
    let moved = text.lines().map(str::trim_start).find(|line| {
        (line.starts_with("store ") || line.contains("= load ")) && line.contains(&array)
    });
    assert_eq!(moved, None, "a whole array is moved\n{source}");
    support::dual_parity(source, Some(expected));
}

#[test]
fn a_large_local_vector_is_zeroed_at_once() {
    zeroed_at_once(&local("INTEGER[100000]", "PRINT v[99999]"), "100000", "0\n");
    zeroed_at_once(
        &local("INTEGER[300][300]", "PRINT v[299][299]"),
        "90000",
        "0\n",
    );
    zeroed_at_once(
        &local("STRING[20000]", "PRINT v[19999] + \".\""),
        "20000",
        ".\n",
    );
}

#[test]
fn a_large_local_vector_of_structs_is_zeroed_at_once() {
    zeroed_at_once(
        &local("Pair[10000]", "PRINT v[9999].a + v[9999].b"),
        "10000",
        "3\n",
    );
    zeroed_at_once(
        &local("Pair[100][100]", "PRINT v[99][99].a + v[99][99].b"),
        "10000",
        "3\n",
    );
}

#[test]
fn a_large_shared_vector_is_zeroed_at_once() {
    zeroed_at_once(
        &shared("INTEGER[200000]", "PRINT Hold.v[199999]"),
        "200000",
        "0\n",
    );
}

/// A default made in a loop is zero again in each turn.
#[test]
fn a_vector_made_in_a_loop_is_zeroed_in_each_turn() {
    let source = "FUNCTION Start() AS VOID
    FOR turn AS INTEGER = 1 TO 3
        LET v AS INTEGER[50000]
        LET rows AS INTEGER[200][200]
        PRINT v[7] + rows[3][4]
        v[7] = turn
        rows[3][4] = turn
        PRINT v[7] + rows[3][4]
    END FOR
END FUNCTION
";
    zeroed_at_once(source, "50000", "0\n2\n0\n4\n0\n6\n");
}

/// The text of LLVM for the program `of` a long vector has less than one byte
/// more for each element more, and the program prints `expected` in both
/// backends.
fn text_of_one_size(of: impl Fn(usize) -> String, expected: &str) {
    let (short, long) = (100, 3000);
    let growth = llvm(&of(long)).len().abs_diff(llvm(&of(short)).len());
    assert!(growth < long - short, "{growth} bytes more\n{}", of(short));
    support::dual_parity(&of(long), Some(expected));
}

#[test]
fn the_text_of_a_shared_vector_of_structs_does_not_grow() {
    let sum = |at: &str| format!("PRINT Hold.v{at}.a + Hold.v{at}.b");
    text_of_one_size(
        |n| shared(&format!("Pair[{n}]"), &sum(&format!("[{}]", n - 1))),
        "3\n",
    );
    text_of_one_size(
        |n| shared(&format!("Pair[{n}][2]"), &sum(&format!("[{}][1]", n - 1))),
        "3\n",
    );
}

#[test]
fn the_text_of_a_shared_matrix_does_not_grow() {
    text_of_one_size(
        |n| {
            shared(
                &format!("INTEGER[{n}][2][3]"),
                &format!("PRINT Hold.v[{}][1][2]", n - 1),
            )
        },
        "0\n",
    );
}

#[test]
fn the_text_of_a_matrix_of_strings_does_not_grow() {
    text_of_one_size(
        |n| {
            local(
                &format!("STRING[{n}][2]"),
                &format!("PRINT v[{}][1] + \".\"", n - 1),
            )
        },
        ".\n",
    );
}

#[test]
fn the_text_of_a_printed_vector_does_not_grow() {
    let zeros = vec!["0"; 3000].join(", ");
    text_of_one_size(
        |n| local(&format!("INTEGER[{n}]"), "PRINT v"),
        &format!("[{zeros}]\n"),
    );
}

/// A task starts with a `STATIC` of its own (0.7.md, "Tasks").
#[test]
fn a_task_finds_its_shared_vectors_of_structs_ready() {
    let source = format!(
        "{PAIR}{}",
        "CLASS Hold
    PUBLIC STATIC pairs AS Pair[3000]
    PUBLIC STATIC rows AS Pair[50][60]
END CLASS
ASYNC FUNCTION Sum(add AS INTEGER) AS INTEGER OR Error
    LET before AS INTEGER = Hold.pairs[2999].b + Hold.rows[49][59].a
    Hold.pairs[2999].b = add
    Hold.rows[49][59].a = add
    RETURN before * 100 + Hold.pairs[2999].b + Hold.rows[49][59].a
END FUNCTION
FUNCTION Start() AS VOID
    Hold.pairs[2999].b = 7
    FOR turn AS INTEGER = 1 TO 2
        LET task AS Task OR Error = ASYNC(Sum, turn)
        IF task IS Task THEN
            PRINT AWAIT(task, 20000) AS INTEGER
        END IF
    END FOR
    PRINT Hold.pairs[2999].b + Hold.rows[49][59].a
END FUNCTION
"
    );
    support::dual_parity(&source, Some("302\n304\n8\n"));
}
