// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `bnc` and the length of a fixed vector, one number of the source: the time
//! LLVM takes does not grow with it.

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
